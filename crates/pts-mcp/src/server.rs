use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, Write};

use pts_core::render_skill_markdown;
use serde_json::{Map, Value, json};

use crate::registry::{McpRegistryConfig, RegisteredSkill, discover_skills, skill_to_mcp_tool};
use crate::runner::{RunSkillRequest, SkillExecutor, SkillRunReport};

const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-03-26", "2024-11-05"];

/// Standard Model Context Protocol (MCP) JSON-RPC 2.0 server exposing the local PTS
/// skill library as agent-callable tools and inspectable resources over stdio.
pub struct McpServer<E: SkillExecutor> {
    config: McpRegistryConfig,
    executor: E,
}

impl<E: SkillExecutor> McpServer<E> {
    pub fn new(config: McpRegistryConfig, executor: E) -> Self {
        Self { config, executor }
    }

    /// Runs the newline-delimited JSON-RPC 2.0 stdio transport loop until EOF.
    pub fn run_stdio(&self) -> io::Result<()> {
        let stdin = io::stdin();
        let stdout = io::stdout();
        let mut out = stdout.lock();

        for line_res in stdin.lock().lines() {
            let line = line_res?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(reply) = self.handle_message(trimmed) {
                out.write_all(reply.as_bytes())?;
                out.write_all(b"\n")?;
                out.flush()?;
            }
        }
        Ok(())
    }

    /// Processes a single JSON-RPC 2.0 message line and returns an optional serialized JSON response.
    pub fn handle_message(&self, raw_line: &str) -> Option<String> {
        let req: Value = match serde_json::from_str(raw_line) {
            Ok(v) => v,
            Err(e) => {
                let err = jsonrpc_error(Value::Null, -32700, format!("Parse error: {e}"));
                return Some(err.to_string());
            }
        };

        let Some(obj) = req.as_object() else {
            let err = jsonrpc_error(Value::Null, -32600, "Invalid Request: expected JSON object");
            return Some(err.to_string());
        };

        let id = obj.get("id").cloned();
        let Some(method) = obj.get("method").and_then(|m| m.as_str()) else {
            return id.map(|req_id| {
                jsonrpc_error(req_id, -32600, "Invalid Request: missing method").to_string()
            });
        };
        let params = obj.get("params").cloned().unwrap_or(Value::Null);

        // Notifications omit `id` and MUST NOT produce a response.
        let Some(req_id) = id else {
            let _ = method;
            return None;
        };

        let response = match method {
            "initialize" => self.handle_initialize(req_id, &params),
            "ping" => jsonrpc_ok(req_id, json!({})),
            "tools/list" => self.handle_tools_list(req_id),
            "tools/call" => self.handle_tools_call(req_id, &params),
            "resources/list" => self.handle_resources_list(req_id),
            "resources/read" => self.handle_resources_read(req_id, &params),
            _ => jsonrpc_error(req_id, -32601, format!("Method not found: {method}")),
        };
        Some(response.to_string())
    }

    fn handle_initialize(&self, id: Value, params: &Value) -> Value {
        let requested = params
            .get("protocolVersion")
            .and_then(|v| v.as_str())
            .unwrap_or(DEFAULT_PROTOCOL_VERSION);
        let negotiated = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
            requested
        } else {
            DEFAULT_PROTOCOL_VERSION
        };

        jsonrpc_ok(
            id,
            json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "tools": { "listChanged": true },
                    "resources": {}
                },
                "serverInfo": {
                    "name": "pts-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": "PTS (Products to Skills) exposes user-demonstrated Windows desktop skills as deterministic 0-Token tools. Call pts_list_skills or inspect run_skill_* tools, verify with dry_run=true when uncertain, and obtain explicit human confirmation before passing approve_confirmations=true on skills containing red-light checkpoints."
            }),
        )
    }

    fn handle_tools_list(&self, id: Value) -> Value {
        let skills = discover_skills(&self.config);
        let mut tools = vec![
            json!({
                "name": "pts_list_skills",
                "description": "列出本地 PTS 技能库中的所有可用桌面自动化技能（含 ID、名称、步骤数、输入变量、红灯确认点及对应的直接调用工具名）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "pts_get_skill_guide",
                "description": "读取指定 PTS 技能的 SKILL.md 图文指南与结构化变量/步骤元数据，便于在调用前了解细节。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "skill_id": {
                            "type": "string",
                            "description": "技能 ID（可通过 pts_list_skills 获取）"
                        }
                    },
                    "required": ["skill_id"],
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "pts_run_skill",
                "description": "按 skill_id 执行指定的本地 PTS 桌面技能（支持传参 vars、dry_run 预演、heal VLM 自愈与红灯确认开关）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "skill_id": {
                            "type": "string",
                            "description": "要运行的技能 ID"
                        },
                        "vars": {
                            "type": "object",
                            "description": "技能输入变量键值对（字符串映射）",
                            "additionalProperties": { "type": "string" }
                        },
                        "dry_run": {
                            "type": "boolean",
                            "default": false,
                            "description": "仅预演定位，不实际点击/输入"
                        },
                        "heal": {
                            "type": "boolean",
                            "default": false,
                            "description": "定位失败时启用 Tier 3 VLM 自愈"
                        },
                        "approve_confirmations": {
                            "type": "boolean",
                            "default": false,
                            "description": "若技能含红灯确认点，需用户明确同意后设为 true"
                        }
                    },
                    "required": ["skill_id"],
                    "additionalProperties": false
                }
            }),
        ];

        for reg in &skills {
            tools.push(skill_to_mcp_tool(reg));
        }

        jsonrpc_ok(id, json!({ "tools": tools }))
    }

    fn handle_tools_call(&self, id: Value, params: &Value) -> Value {
        let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
            return jsonrpc_error(id, -32602, "Invalid params: missing tool name");
        };
        let args = params
            .get("arguments")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();

        let skills = discover_skills(&self.config);
        match name {
            "pts_list_skills" => {
                let items: Vec<Value> = skills
                    .iter()
                    .map(|reg| {
                        json!({
                            "id": reg.package.id,
                            "tool_name": reg.tool_name,
                            "name": reg.package.name,
                            "description": reg.package.description,
                            "step_count": reg.package.steps.len(),
                            "inputs": reg.package.inputs,
                            "confirm_checkpoints": reg.checkpoints.iter().map(|c| json!({
                                "step_id": c.step_id,
                                "intent": c.intent,
                                "reason": c.reason,
                            })).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                let payload = serde_json::to_string_pretty(&json!({
                    "count": items.len(),
                    "skills": items,
                }))
                .unwrap_or_else(|_| "{}".into());
                jsonrpc_ok(id, mcp_tool_text(payload, false))
            }
            "pts_get_skill_guide" => {
                let Some(skill_id) = args.get("skill_id").and_then(|v| v.as_str()) else {
                    return jsonrpc_ok(
                        id,
                        mcp_tool_text("缺少必需参数 skill_id".into(), true),
                    );
                };
                let Some(reg) = find_skill(&skills, skill_id) else {
                    return jsonrpc_ok(
                        id,
                        mcp_tool_text(format!("未找到技能：{skill_id}"), true),
                    );
                };
                let md = fs::read_to_string(reg.dir_path.join("SKILL.md"))
                    .unwrap_or_else(|_| render_skill_markdown(&reg.package));
                jsonrpc_ok(id, mcp_tool_text(md, false))
            }
            "pts_run_skill" => {
                let Some(skill_id) = args.get("skill_id").and_then(|v| v.as_str()) else {
                    return jsonrpc_ok(
                        id,
                        mcp_tool_text("缺少必需参数 skill_id".into(), true),
                    );
                };
                let Some(reg) = find_skill(&skills, skill_id) else {
                    return jsonrpc_ok(
                        id,
                        mcp_tool_text(format!("未找到技能：{skill_id}"), true),
                    );
                };
                let mut vars = HashMap::new();
                if let Some(vmap) = args.get("vars").and_then(|v| v.as_object()) {
                    for (k, v) in vmap {
                        vars.insert(k.clone(), value_to_string(v));
                    }
                }
                let run_req = RunSkillRequest {
                    vars,
                    dry_run: arg_bool(&args, "dry_run"),
                    heal: arg_bool(&args, "heal"),
                    approve_confirmations: arg_bool(&args, "approve_confirmations"),
                };
                self.dispatch_execution(id, reg, &run_req)
            }
            other => {
                let Some(reg) = skills.iter().find(|s| s.tool_name == other) else {
                    return jsonrpc_error(id, -32602, format!("Unknown tool: {other}"));
                };
                let mut vars = HashMap::new();
                for (k, v) in &args {
                    if matches!(k.as_str(), "dry_run" | "heal" | "approve_confirmations") {
                        continue;
                    }
                    vars.insert(k.clone(), value_to_string(v));
                }
                let run_req = RunSkillRequest {
                    vars,
                    dry_run: arg_bool(&args, "dry_run"),
                    heal: arg_bool(&args, "heal"),
                    approve_confirmations: arg_bool(&args, "approve_confirmations"),
                };
                self.dispatch_execution(id, reg, &run_req)
            }
        }
    }

    fn dispatch_execution(
        &self,
        id: Value,
        reg: &RegisteredSkill,
        run_req: &RunSkillRequest,
    ) -> Value {
        match self.executor.execute(reg, run_req, &self.config) {
            Ok(report) => {
                let is_error = report.status != "ok";
                let body = format_run_report(&report);
                jsonrpc_ok(id, mcp_tool_text(body, is_error))
            }
            Err(e) => jsonrpc_ok(id, mcp_tool_text(format!("执行失败：{e}"), true)),
        }
    }

    fn handle_resources_list(&self, id: Value) -> Value {
        let skills = discover_skills(&self.config);
        let mut resources = Vec::with_capacity(skills.len() * 2);
        for reg in &skills {
            resources.push(json!({
                "uri": format!("pts://skills/{}/SKILL.md", reg.package.id),
                "name": format!("{} (SKILL.md)", reg.package.name),
                "description": reg.package.description,
                "mimeType": "text/markdown"
            }));
            resources.push(json!({
                "uri": format!("pts://skills/{}/skill.json", reg.package.id),
                "name": format!("{} (skill.json)", reg.package.name),
                "description": format!("Structured skill manifest for {}", reg.package.id),
                "mimeType": "application/json"
            }));
        }
        jsonrpc_ok(id, json!({ "resources": resources }))
    }

    fn handle_resources_read(&self, id: Value, params: &Value) -> Value {
        let Some(uri) = params.get("uri").and_then(|v| v.as_str()) else {
            return jsonrpc_error(id, -32602, "Invalid params: missing resource uri");
        };
        let Some(rest) = uri.strip_prefix("pts://skills/") else {
            return jsonrpc_error(id, -32602, format!("Unsupported resource URI: {uri}"));
        };
        let Some((skill_id, file_name)) = rest.rsplit_once('/') else {
            return jsonrpc_error(id, -32602, format!("Malformed resource URI: {uri}"));
        };
        let skills = discover_skills(&self.config);
        let Some(reg) = find_skill(&skills, skill_id) else {
            return jsonrpc_error(id, -32602, format!("Skill not found: {skill_id}"));
        };
        match file_name {
            "SKILL.md" => {
                let text = fs::read_to_string(reg.dir_path.join("SKILL.md"))
                    .unwrap_or_else(|_| render_skill_markdown(&reg.package));
                jsonrpc_ok(
                    id,
                    json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "text/markdown",
                            "text": text
                        }]
                    }),
                )
            }
            "skill.json" => {
                let text = serde_json::to_string_pretty(&reg.package).unwrap_or_default();
                jsonrpc_ok(
                    id,
                    json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "application/json",
                            "text": text
                        }]
                    }),
                )
            }
            _ => jsonrpc_error(id, -32602, format!("Unknown skill resource: {file_name}")),
        }
    }
}

fn find_skill<'a>(skills: &'a [RegisteredSkill], skill_id: &str) -> Option<&'a RegisteredSkill> {
    skills
        .iter()
        .find(|s| s.package.id == skill_id || s.tool_name == skill_id)
}

fn arg_bool(args: &Map<String, Value>, key: &str) -> bool {
    args.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

fn value_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn mcp_tool_text(text: String, is_error: bool) -> Value {
    json!({
        "content": [{
            "type": "text",
            "text": text
        }],
        "isError": is_error
    })
}

fn format_run_report(report: &SkillRunReport) -> String {
    serde_json::to_string_pretty(report).unwrap_or_else(|_| report.summary.clone())
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into()
        }
    })
}
