import type {
  ConditionBranch,
  ExtractSubskillResult,
  SkillPackage,
  WorkflowEdge,
  WorkflowGraph,
  WorkflowNode,
} from "./types";

export interface AvailableVarOption {
  key: string;
  label: string;
  sourceNodeId: string;
  sourceLabel: string;
}

export type NewNodePreset =
  | "type_text"
  | "hotkey"
  | "wait"
  | "extract"
  | "transform"
  | "condition"
  | "loop"
  | "llm"
  | "human_gate"
  | "sub_skill"
  | "comment";

export interface PortDef {
  id: string;
  label: string;
  tone: "default" | "branch" | "else" | "error";
}

export function ensureSkillWorkflow(pkg: SkillPackage): WorkflowGraph {
  if (pkg.workflow && pkg.workflow.nodes.length > 0) {
    return pkg.workflow;
  }
  const spacingX = 310;
  const baseY = 180;
  const nodes: WorkflowNode[] = [
    {
      id: "start",
      label: "开始",
      position: { x: 60, y: baseY },
      compiled: true,
      error_policy: { strategy: "fail_or_teach" },
      kind: {
        type: "start",
        inputs: pkg.inputs.map((inp) => ({
          key: inp.key,
          label: inp.label,
          var_type: "string",
          example: inp.example ?? null,
          default_value: inp.default_value ?? null,
          required: false,
        })),
      },
    },
  ];
  const edges: WorkflowEdge[] = [];
  let prevId = "start";
  pkg.steps.forEach((step, idx) => {
    const id = step.id || `step-${String(idx + 1).padStart(2, "0")}`;
    nodes.push({
      id,
      label: step.intent || `步骤 ${idx + 1}`,
      position: { x: 60 + (idx + 1) * spacingX, y: baseY },
      compiled: false,
      error_policy: { strategy: "fail_or_teach" },
      kind: { type: "ui_action", step },
    });
    edges.push({
      id: `e-${prevId}-${id}`,
      source: prevId,
      source_handle: "out",
      target: id,
      target_handle: "in",
    });
    prevId = id;
  });
  nodes.push({
    id: "end",
    label: "结束",
    position: { x: 60 + (pkg.steps.length + 1) * spacingX, y: baseY },
    compiled: true,
    error_policy: { strategy: "fail_or_teach" },
    kind: { type: "end", outputs: pkg.outputs ?? [] },
  });
  edges.push({
    id: `e-${prevId}-end`,
    source: prevId,
    source_handle: "out",
    target: "end",
    target_handle: "in",
  });
  return { nodes, edges, groups: [] };
}

export function collectAvailableVars(graph: WorkflowGraph): AvailableVarOption[] {
  const out: AvailableVarOption[] = [];
  const seen = new Set<string>();
  const add = (key: string, label: string, node: WorkflowNode) => {
    const k = key.trim();
    if (!k || seen.has(k)) return;
    seen.add(k);
    out.push({
      key: k,
      label: label || k,
      sourceNodeId: node.id,
      sourceLabel: node.label,
    });
  };

  for (const node of graph.nodes) {
    if (node.kind.type === "start") {
      for (const inp of node.kind.inputs) {
        add(inp.key, inp.label, node);
      }
    } else if (node.kind.type === "extract") {
      add(node.kind.save_as, `读屏提取 (${node.label})`, node);
    } else if (node.kind.type === "transform") {
      add(node.kind.save_as, `变量变换 (${node.label})`, node);
    } else if (node.kind.type === "ui_action" && node.kind.step.action.type === "extract_value") {
      add(node.kind.step.action.save_as, node.label, node);
    } else if (node.kind.type === "human_gate") {
      for (const fld of node.kind.input_fields) {
        add(fld.key, fld.label, node);
      }
    } else if (node.kind.type === "loop") {
      add(node.kind.item_var || "item", `循环当前项 (${node.label})`, node);
      add(node.kind.index_var || "index", `循环索引 (${node.label})`, node);
      add("loop.item", `Loop 默认当前项 (${node.label})`, node);
      add("loop.index", `Loop 默认索引 (${node.label})`, node);
      if (node.kind.save_as?.trim()) {
        add(node.kind.save_as, `循环收集结果 (${node.label})`, node);
      }
    } else if (node.kind.type === "llm") {
      for (const ov of node.kind.output_vars) {
        add(ov, `LLM 输出 (${node.label})`, node);
      }
      add(`${node.id}.raw_text`, `LLM 原文 (${node.label})`, node);
    } else if (node.kind.type === "sub_skill") {
      const pfx = node.kind.output_prefix.trim();
      if (pfx) {
        add(pfx, `子技能结果前缀 (${node.label})`, node);
      }
    }
  }
  return out;
}

function scanTemplateKeys(raw: string | null | undefined, acc: Set<string>) {
  if (!raw) return;
  const re = /\{\{\s*([a-zA-Z0-9_.]+)\s*\}\}/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(raw)) !== null) {
    acc.add(m[1].split(".")[0]);
  }
}

export function extractVarRefsFromNode(node: WorkflowNode): string[] {
  const refs = new Set<string>();
  const k = node.kind;
  if (k.type === "ui_action" && k.step.action.type === "type_text") {
    scanTemplateKeys(k.step.action.text, refs);
  } else if (k.type === "transform") {
    scanTemplateKeys(k.expr, refs);
  } else if (k.type === "condition") {
    for (const br of k.branches) {
      for (const cl of br.clauses) {
        if (cl.kind === "var_compare") {
          scanTemplateKeys(cl.left_expr, refs);
          scanTemplateKeys(cl.right_expr, refs);
        } else {
          scanTemplateKeys(cl.text, refs);
        }
      }
    }
  } else if (k.type === "end") {
    for (const o of k.outputs) {
      scanTemplateKeys(o.value_expr, refs);
    }
  } else if (k.type === "llm") {
    scanTemplateKeys(k.system_prompt, refs);
    scanTemplateKeys(k.user_prompt, refs);
  } else if (k.type === "loop") {
    if (k.loop_mode.mode === "for_each") {
      scanTemplateKeys(k.loop_mode.list_expr, refs);
    } else {
      scanTemplateKeys(k.loop_mode.count_expr, refs);
    }
    scanTemplateKeys(k.collect_expr, refs);
  } else if (k.type === "human_gate") {
    scanTemplateKeys(k.prompt, refs);
  } else if (k.type === "sub_skill") {
    for (const val of Object.values(k.input_bindings)) {
      scanTemplateKeys(val, refs);
    }
  }
  return Array.from(refs);
}

export function extractVarOutputsFromNode(node: WorkflowNode): string[] {
  const k = node.kind;
  if (k.type === "start") {
    return k.inputs.map((i) => i.key).filter(Boolean);
  }
  if (k.type === "extract" || k.type === "transform") {
    return k.save_as.trim() ? [k.save_as.trim()] : [];
  }
  if (k.type === "ui_action" && k.step.action.type === "extract_value") {
    return k.step.action.save_as ? [k.step.action.save_as] : [];
  }
  if (k.type === "loop") {
    const out = [k.item_var || "item", k.index_var || "index"];
    if (k.save_as?.trim()) out.push(k.save_as.trim());
    return out;
  }
  if (k.type === "llm") {
    return k.output_vars.filter((v) => v.trim().length > 0);
  }
  if (k.type === "human_gate") {
    return k.input_fields.map((f) => f.key).filter(Boolean);
  }
  if (k.type === "sub_skill") {
    return k.output_prefix.trim() ? [k.output_prefix.trim()] : [];
  }
  if (k.type === "end") {
    return k.outputs.map((o) => o.key).filter(Boolean);
  }
  return [];
}

export function getOutputPorts(node: WorkflowNode): PortDef[] {
  if (node.kind.type === "end" || node.kind.type === "comment") {
    return [];
  }
  if (node.kind.type === "condition") {
    const ports: PortDef[] = node.kind.branches.map((br, idx) => ({
      id: br.id,
      label: br.label || `分支 ${idx + 1}`,
      tone: "branch" as const,
    }));
    ports.push({ id: "else", label: "Else", tone: "else" });
    if (node.error_policy.strategy === "error_branch") {
      ports.push({ id: "on_error", label: "异常", tone: "error" });
    }
    return ports;
  }
  const ports: PortDef[] = [{ id: "out", label: "", tone: "default" }];
  if (node.error_policy.strategy === "error_branch") {
    ports.push({ id: "on_error", label: "异常", tone: "error" });
  }
  return ports;
}

export function wouldCreateCycle(
  graph: WorkflowGraph,
  sourceId: string,
  targetId: string,
): boolean {
  if (sourceId === targetId) return true;
  const visited = new Set<string>();
  const stack = [targetId];
  while (stack.length > 0) {
    const cur = stack.pop()!;
    if (cur === sourceId) return true;
    if (visited.has(cur)) continue;
    visited.add(cur);
    for (const e of graph.edges) {
      if (e.source === cur && !visited.has(e.target)) {
        stack.push(e.target);
      }
    }
  }
  return false;
}

export const BASE_NODE_WIDTH = 252;
export const LOOP_MIN_WIDTH = 360;
export const LOOP_MIN_HEIGHT = 236;

export function getLoopContainerSize(
  loopNode: WorkflowNode,
  allNodes: WorkflowNode[],
): { width: number; height: number; children: WorkflowNode[] } {
  const children = allNodes.filter((n) => n.parent_loop_id === loopNode.id);
  if (children.length === 0) {
    return { width: LOOP_MIN_WIDTH, height: LOOP_MIN_HEIGHT, children };
  }
  let maxRight = loopNode.position.x + LOOP_MIN_WIDTH;
  let maxBottom = loopNode.position.y + LOOP_MIN_HEIGHT;
  for (const ch of children) {
    maxRight = Math.max(maxRight, ch.position.x + BASE_NODE_WIDTH + 28);
    maxBottom = Math.max(maxBottom, ch.position.y + 158 + 30);
  }
  return {
    width: Math.max(LOOP_MIN_WIDTH, Math.round(maxRight - loopNode.position.x)),
    height: Math.max(LOOP_MIN_HEIGHT, Math.round(maxBottom - loopNode.position.y)),
    children,
  };
}

function topoSortScope(scopeNodes: WorkflowNode[], scopeEdges: WorkflowEdge[]): string[] {
  const byId = new Map(scopeNodes.map((n) => [n.id, n]));
  const inDeg = new Map<string, number>();
  const adj = new Map<string, string[]>();
  for (const n of scopeNodes) {
    inDeg.set(n.id, 0);
    adj.set(n.id, []);
  }
  for (const e of scopeEdges) {
    if (!byId.has(e.source) || !byId.has(e.target)) continue;
    adj.get(e.source)!.push(e.target);
    inDeg.set(e.target, (inDeg.get(e.target) ?? 0) + 1);
  }
  const queue: string[] = [];
  for (const n of scopeNodes) {
    if ((inDeg.get(n.id) ?? 0) === 0) queue.push(n.id);
  }
  const topo: string[] = [];
  while (queue.length > 0) {
    const u = queue.shift()!;
    topo.push(u);
    for (const v of adj.get(u) ?? []) {
      const next = (inDeg.get(v) ?? 0) - 1;
      inDeg.set(v, next);
      if (next === 0) queue.push(v);
    }
  }
  for (const n of scopeNodes) {
    if (!topo.includes(n.id)) topo.push(n.id);
  }
  return topo;
}

export function autoLayoutGraph(graph: WorkflowGraph): WorkflowGraph {
  const nodes = graph.nodes.map((n) => ({ ...n, position: { ...n.position } }));
  const byId = new Map(nodes.map((n) => [n.id, n]));

  const loopDims = new Map<string, { width: number; height: number; children: WorkflowNode[] }>();
  for (const loopNode of nodes.filter((n) => n.kind.type === "loop")) {
    const children = nodes.filter((n) => n.parent_loop_id === loopNode.id);
    if (children.length === 0) {
      loopDims.set(loopNode.id, { width: LOOP_MIN_WIDTH, height: LOOP_MIN_HEIGHT, children: [] });
      continue;
    }
    const childSet = new Set(children.map((c) => c.id));
    const innerEdges = graph.edges.filter(
      (e) => childSet.has(e.source) && childSet.has(e.target),
    );
    const innerTopo = topoSortScope(children, innerEdges);
    const preds = new Map<string, string[]>();
    for (const c of children) preds.set(c.id, []);
    for (const e of innerEdges) {
      if (preds.has(e.target)) preds.get(e.target)!.push(e.source);
    }
    const innerRank = new Map<string, number>();
    for (const id of innerTopo) {
      const ps = preds.get(id) ?? [];
      innerRank.set(id, ps.length === 0 ? 0 : Math.max(...ps.map((p) => (innerRank.get(p) ?? 0) + 1)));
    }
    const cols = new Map<number, WorkflowNode[]>();
    for (const id of innerTopo) {
      const r = innerRank.get(id) ?? 0;
      const arr = cols.get(r) ?? [];
      arr.push(byId.get(id)!);
      cols.set(r, arr);
    }
    const innerColGap = 290;
    const innerRowGap = 155;
    let maxRight = LOOP_MIN_WIDTH;
    let maxBottom = LOOP_MIN_HEIGHT;
    for (const [r, arr] of cols.entries()) {
      arr.forEach((child, idx) => {
        const relX = 24 + r * innerColGap;
        const relY = 114 + idx * innerRowGap;
        child.position = { x: loopNode.position.x + relX, y: loopNode.position.y + relY };
        maxRight = Math.max(maxRight, relX + BASE_NODE_WIDTH + 24);
        maxBottom = Math.max(maxBottom, relY + 158 + 30);
      });
    }
    loopDims.set(loopNode.id, {
      width: Math.max(LOOP_MIN_WIDTH, maxRight),
      height: Math.max(LOOP_MIN_HEIGHT, maxBottom),
      children,
    });
  }

  const topNodes = nodes.filter((n) => !n.parent_loop_id && n.kind.type !== "comment");
  const topSet = new Set(topNodes.map((n) => n.id));
  const topEdges = graph.edges.filter((e) => topSet.has(e.source) && topSet.has(e.target));
  const topo = topoSortScope(topNodes, topEdges);

  const preds = new Map<string, string[]>();
  for (const n of topNodes) preds.set(n.id, []);
  for (const e of topEdges) preds.get(e.target)!.push(e.source);

  const rank = new Map<string, number>();
  for (const id of topo) {
    const ps = preds.get(id) ?? [];
    const r = ps.length === 0 ? 0 : Math.max(...ps.map((p) => (rank.get(p) ?? 0) + 1));
    rank.set(id, r);
  }

  const columns = new Map<number, WorkflowNode[]>();
  for (const id of topo) {
    const r = rank.get(id) ?? 0;
    const list = columns.get(r) ?? [];
    list.push(byId.get(id)!);
    columns.set(r, list);
  }

  const sortedRanks = Array.from(columns.keys()).sort((a, b) => a - b);
  let cursorX = 60;
  for (const r of sortedRanks) {
    const list = columns.get(r) ?? [];
    let colMaxWidth = BASE_NODE_WIDTH;
    let cursorY = 90;
    for (const node of list) {
      const dim = loopDims.get(node.id);
      const nodeW = dim ? dim.width : BASE_NODE_WIDTH;
      const nodeH = dim ? dim.height : 148;
      colMaxWidth = Math.max(colMaxWidth, nodeW);

      const oldX = node.position.x;
      const oldY = node.position.y;
      node.position = { x: cursorX, y: cursorY };
      if (dim) {
        const dx = cursorX - oldX;
        const dy = cursorY - oldY;
        for (const ch of dim.children) {
          ch.position = { x: ch.position.x + dx, y: ch.position.y + dy };
        }
      }
      cursorY += nodeH + 40;
    }
    cursorX += colMaxWidth + 80;
  }

  return { ...graph, nodes };
}

export function createNodeFromPreset(
  preset: NewNodePreset,
  position: { x: number; y: number },
  existingNodes: WorkflowNode[],
  parentLoopId: string | null = null,
): WorkflowNode {
  const existingIds = new Set(existingNodes.map((n) => n.id));
  const nextId = (prefix: string) => {
    let idx = existingNodes.length + 1;
    let candidate = `${prefix}_${idx}`;
    while (existingIds.has(candidate)) {
      idx += 1;
      candidate = `${prefix}_${idx}`;
    }
    return candidate;
  };

  const buildBase = (): WorkflowNode => {
    switch (preset) {
    case "type_text": {
      const id = nextId("type");
      return {
        id,
        label: "输入文本",
        position,
        compiled: true,
        error_policy: { strategy: "fail_or_teach" },
        kind: {
          type: "ui_action",
          step: {
            id,
            intent: "输入文本",
            action: { type: "type_text", text: "" },
            safety: { level: "safe" },
          },
        },
      };
    }
    case "hotkey": {
      const id = nextId("hotkey");
      return {
        id,
        label: "按键 Enter",
        position,
        compiled: true,
        error_policy: { strategy: "fail_or_teach" },
        kind: {
          type: "ui_action",
          step: {
            id,
            intent: "按键 Enter",
            action: { type: "hotkey", keys: ["Enter"] },
            safety: { level: "safe" },
          },
        },
      };
    }
    case "wait": {
      const id = nextId("wait");
      return {
        id,
        label: "等待 1000ms",
        position,
        compiled: true,
        error_policy: { strategy: "fail_or_teach" },
        kind: {
          type: "ui_action",
          step: {
            id,
            intent: "等待 1000ms",
            action: { type: "wait", ms: 1000 },
            safety: { level: "safe" },
          },
        },
      };
    }
    case "extract": {
      const id = nextId("extract");
      return {
        id,
        label: "读取屏幕/剪贴板",
        position,
        compiled: true,
        error_policy: { strategy: "fail_or_teach" },
        kind: {
          type: "extract",
          source: "clipboard",
          locator: null,
          pattern: null,
          save_as: `val_${existingNodes.length + 1}`,
        },
      };
    }
    case "transform": {
      const id = nextId("transform");
      return {
        id,
        label: "变量变换",
        position,
        compiled: true,
        error_policy: { strategy: "fail_or_teach" },
        kind: {
          type: "transform",
          mode: "template",
          expr: "",
          pattern: null,
          save_as: `var_${existingNodes.length + 1}`,
        },
      };
    }
    case "condition": {
      const id = nextId("cond");
      const defaultBranch: ConditionBranch = {
        id: "case_1",
        label: "条件成立",
        logic: "and",
        clauses: [
          {
            kind: "var_compare",
            left_expr: "",
            op: "not_empty",
            right_expr: "",
          },
        ],
      };
      return {
        id,
        label: "条件分支 (If/Else)",
        position,
        compiled: true,
        error_policy: { strategy: "fail_or_teach" },
        kind: {
          type: "condition",
          branches: [defaultBranch],
        },
      };
    }
    case "loop": {
      const id = nextId("loop");
      return {
        id,
        label: "循环容器 (Loop)",
        position,
        compiled: true,
        error_policy: { strategy: "fail_or_teach" },
        kind: {
          type: "loop",
          loop_mode: { mode: "repeat", count_expr: "3" },
          max_iterations: 20,
          item_var: "item",
          index_var: "index",
          collect_expr: null,
          save_as: `${id}_results`,
        },
      };
    }
    case "llm": {
      const id = nextId("llm");
      return {
        id,
        label: "大模型推理 (LLM)",
        position,
        compiled: true,
        error_policy: { strategy: "fail_or_teach" },
        kind: {
          type: "llm",
          system_prompt: "你是一个严谨的桌面自动化流程助手，请按要求分析输入并给出简洁准确的结果。",
          user_prompt: "",
          response_format: "text",
          output_vars: [`${id}_answer`],
          use_vision_screenshot: false,
        },
      };
    }
    case "human_gate": {
      const id = nextId("gate");
      return {
        id,
        label: "人工介入 / 表单确认",
        position,
        compiled: true,
        error_policy: { strategy: "fail_or_teach" },
        kind: {
          type: "human_gate",
          mode: "approve",
          prompt: "请确认当前信息无误后点击继续，或中止执行。",
          input_fields: [],
        },
      };
    }
    case "sub_skill": {
      const id = nextId("sub");
      return {
        id,
        label: "调用子技能 (SubSkill)",
        position,
        compiled: true,
        error_policy: { strategy: "fail_or_teach" },
        kind: {
          type: "sub_skill",
          skill_id: "",
          input_bindings: {},
          output_prefix: `${id}_out`,
        },
      };
    }
    case "comment": {
      const id = nextId("note");
      return {
        id,
        label: "流程注释",
        position,
        compiled: true,
        error_policy: { strategy: "skip" },
        kind: {
          type: "comment",
          note: "在此填写步骤说明或注意事项（仅作画布标注，不参与运行）",
        },
      };
    }
    }
  };

  const node = buildBase();
  return parentLoopId ? { ...node, parent_loop_id: parentLoopId } : node;
}

export function replaceSelectionWithSubskill(
  graph: WorkflowGraph,
  selectedIds: string[],
  extracted: ExtractSubskillResult,
): WorkflowGraph {
  const expanded = new Set(
    selectedIds.filter((id) => {
      const node = graph.nodes.find((n) => n.id === id);
      return node && node.kind.type !== "start" && node.kind.type !== "end";
    }),
  );
  let changed = true;
  while (changed) {
    changed = false;
    for (const node of graph.nodes) {
      if (node.parent_loop_id && expanded.has(node.parent_loop_id) && !expanded.has(node.id)) {
        if (node.kind.type !== "start" && node.kind.type !== "end") {
          expanded.add(node.id);
          changed = true;
        }
      }
    }
  }
  const picked = graph.nodes.filter((n) => expanded.has(n.id));
  if (picked.length === 0) return graph;

  const avgX = picked.reduce((acc, n) => acc + n.position.x, 0) / picked.length;
  const minY = Math.min(...picked.map((n) => n.position.y));
  const topParents = new Set(
    picked.map((n) => n.parent_loop_id ?? null).filter((p) => p && !expanded.has(p)),
  );
  const inheritedLoopParent = topParents.size === 1 ? Array.from(topParents)[0] : null;

  const existingIds = new Set(graph.nodes.map((n) => n.id));
  let idx = graph.nodes.length + 1;
  let subNodeId = `sub_${idx}`;
  while (existingIds.has(subNodeId)) {
    idx += 1;
    subNodeId = `sub_${idx}`;
  }

  const inputBindings: Record<string, string> = {};
  for (const inp of extracted.inputs) {
    inputBindings[inp.key] = `{{${inp.key}}}`;
  }

  const subNode: WorkflowNode = {
    id: subNodeId,
    label: extracted.child_name,
    position: { x: Math.round(avgX), y: Math.round(minY) },
    parent_loop_id: inheritedLoopParent,
    compiled: true,
    error_policy: { strategy: "fail_or_teach" },
    kind: {
      type: "sub_skill",
      skill_id: extracted.child_id,
      input_bindings: inputBindings,
      output_prefix: extracted.outputs.length === 1 ? extracted.outputs[0].key : `${subNodeId}_out`,
    },
  };

  const remainingNodes = graph.nodes.filter((n) => !expanded.has(n.id));
  remainingNodes.push(subNode);

  const edgeDedup = new Set<string>();
  const nextEdges: WorkflowEdge[] = [];
  const pushEdge = (e: WorkflowEdge) => {
    const key = `${e.source}:${e.source_handle}->${e.target}:${e.target_handle}`;
    if (edgeDedup.has(key)) return;
    edgeDedup.add(key);
    nextEdges.push(e);
  };

  for (const e of graph.edges) {
    const srcIn = expanded.has(e.source);
    const dstIn = expanded.has(e.target);
    if (srcIn && dstIn) continue;
    if (!srcIn && dstIn) {
      pushEdge({
        ...e,
        id: `e-sub-in-${e.source}-${e.source_handle}`,
        target: subNodeId,
        target_handle: "in",
      });
    } else if (srcIn && !dstIn) {
      pushEdge({
        ...e,
        id: `e-sub-out-${e.target}`,
        source: subNodeId,
        source_handle: "out",
      });
    } else {
      pushEdge(e);
    }
  }

  return {
    ...graph,
    nodes: remainingNodes,
    edges: nextEdges,
  };
}

export function syncPackageFromWorkflow(pkg: SkillPackage): SkillPackage {
  const wf = pkg.workflow;
  if (!wf) return pkg;
  const startNode = wf.nodes.find((n) => n.kind.type === "start");
  const endNode = wf.nodes.find((n) => n.kind.type === "end");
  const nextInputs =
    startNode && startNode.kind.type === "start"
      ? startNode.kind.inputs.map((d) => ({
          key: d.key,
          label: d.label,
          type: d.var_type,
          example: d.example ?? null,
          default_value: d.default_value ?? null,
        }))
      : pkg.inputs;
  const nextOutputs =
    endNode && endNode.kind.type === "end" ? endNode.kind.outputs : pkg.outputs ?? [];

  // Topological sort for linear UiAction steps
  const inDeg = new Map<string, number>();
  const adj = new Map<string, string[]>();
  const nodeMap = new Map(wf.nodes.map((n) => [n.id, n]));
  for (const n of wf.nodes) {
    inDeg.set(n.id, 0);
    adj.set(n.id, []);
  }
  for (const e of wf.edges) {
    if (!nodeMap.has(e.source) || !nodeMap.has(e.target)) continue;
    adj.get(e.source)!.push(e.target);
    inDeg.set(e.target, (inDeg.get(e.target) ?? 0) + 1);
  }
  const q: string[] = [];
  for (const n of wf.nodes) {
    if ((inDeg.get(n.id) ?? 0) === 0) q.push(n.id);
  }
  const steps = [];
  while (q.length > 0) {
    const id = q.shift()!;
    const node = nodeMap.get(id);
    if (node && node.kind.type === "ui_action") {
      steps.push({ ...node.kind.step, intent: node.label || node.kind.step.intent });
    }
    for (const v of adj.get(id) ?? []) {
      const next = (inDeg.get(v) ?? 0) - 1;
      inDeg.set(v, next);
      if (next === 0) q.push(v);
    }
  }

  return {
    ...pkg,
    schema_version: 2,
    inputs: nextInputs,
    outputs: nextOutputs,
    steps,
  };
}
