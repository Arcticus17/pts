<script lang="ts">
  import Icons from "./Icons.svelte";
  import { ptsBridge } from "../bridge";
  import { collectAvailableVars } from "../workflowUtils";
  import type {
    CompareOp,
    ConditionBranch,
    ConditionClause,
    ExtractSource,
    NodeErrorPolicy,
    NodeRunState,
    PatchSummary,
    SkillPackage,
    SkillSummary,
    TransformMode,
    UiCheckKind,
    WorkflowGraph,
    WorkflowNode,
    WorkflowVarType,
  } from "../types";

  let {
    skill = $bindable(),
    graph = $bindable(),
    nodeId,
    skills = [],
    replaying,
    thumbnails,
    skillPatches,
    runState,
    onMarkDirty,
    onBackToRun,
    onRunFromNode,
    onRunSingleNode,
    onPromoteNodeVar,
    onClearPatch,
    onPreviewImage,
    onRecordFromPort,
  }: {
    skill: SkillPackage;
    graph: WorkflowGraph;
    nodeId: string;
    skills?: SkillSummary[];
    replaying: boolean;
    thumbnails: Record<string, string>;
    skillPatches: Record<string, PatchSummary>;
    runState: NodeRunState | undefined;
    onMarkDirty: () => void;
    onBackToRun: () => void;
    onRunFromNode: (nodeId: string) => void;
    onRunSingleNode: (nodeId: string) => void;
    onPromoteNodeVar: (nodeId: string) => void;
    onClearPatch: (stepId: string) => void;
    onPreviewImage: (payload: { src: string; stepNumber: string; caption: string }) => void;
    onRecordFromPort?: (
      sourceNodeId: string,
      sourceHandle: string,
      parentLoopId?: string | null,
    ) => void;
  } = $props();

  let varMenuTarget = $state<string | null>(null);
  let subskillMeta = $state<{
    inputs: Array<{ key: string; label: string }>;
    outputs: Array<{ key: string; label: string }>;
  } | null>(null);

  const node = $derived(graph.nodes.find((n) => n.id === nodeId) ?? null);
  const availableVars = $derived(collectAvailableVars(graph));
  const uiNodesWithLocators = $derived(
    graph.nodes.filter((n) => n.kind.type === "ui_action" && Boolean(n.kind.step.locator)),
  );
  const callableSubskills = $derived(skills.filter((s) => s.id !== skill.id));

  $effect(() => {
    const cur = node;
    if (cur?.kind.type === "sub_skill" && cur.kind.skill_id) {
      const targetId = cur.kind.skill_id;
      const match = callableSubskills.find((s) => s.id === targetId);
      if (match) {
        ptsBridge
          .loadSkill(match.dir_path)
          .then((pkg) => {
            subskillMeta = {
              inputs: pkg.inputs.map((i) => ({ key: i.key, label: i.label })),
              outputs: (pkg.outputs ?? []).map((o) => ({ key: o.key, label: o.label })),
            };
          })
          .catch(() => {
            subskillMeta = null;
          });
      } else {
        subskillMeta = null;
      }
    } else {
      subskillMeta = null;
    }
  });

  function mutateNode(updater: (n: WorkflowNode) => WorkflowNode) {
    graph = {
      ...graph,
      nodes: graph.nodes.map((n) => (n.id === nodeId ? updater(n) : n)),
    };
    onMarkDirty();
  }

  function updateLabel(nextLabel: string) {
    mutateNode((n) => {
      if (n.kind.type === "ui_action") {
        return { ...n, label: nextLabel, kind: { ...n.kind, step: { ...n.kind.step, intent: nextLabel } } };
      }
      return { ...n, label: nextLabel };
    });
  }

  function updateErrorPolicy(strategy: NodeErrorPolicy["strategy"]) {
    let next: NodeErrorPolicy;
    if (strategy === "retry") {
      next = { strategy: "retry", max_attempts: 2, backoff_ms: 800 };
    } else if (strategy === "error_branch") {
      next = { strategy: "error_branch" };
    } else if (strategy === "skip") {
      next = { strategy: "skip" };
    } else {
      next = { strategy: "fail_or_teach" };
    }
    mutateNode((n) => ({ ...n, error_policy: next }));
  }

  function insertVarToken(fieldKey: string, varKey: string) {
    varMenuTarget = null;
    const token = `{{${varKey}}}`;
    mutateNode((n) => {
      const k = n.kind;
      if (k.type === "ui_action" && k.step.action.type === "type_text" && fieldKey === "type_text") {
        return {
          ...n,
          kind: { ...k, step: { ...k.step, action: { type: "type_text", text: `${k.step.action.text}${token}` } } },
        };
      }
      if (k.type === "transform" && fieldKey === "transform_expr") {
        return { ...n, kind: { ...k, expr: `${k.expr}${token}` } };
      }
      if (fieldKey.startsWith("end_out:") && k.type === "end") {
        const idx = Number(fieldKey.split(":")[1]);
        const outputs = k.outputs.map((o, i) => (i === idx ? { ...o, value_expr: `${o.value_expr}${token}` } : o));
        return { ...n, kind: { ...k, outputs } };
      }
      if (fieldKey.startsWith("cond:") && k.type === "condition") {
        const [, bIdxStr, cIdxStr, side] = fieldKey.split(":");
        const bIdx = Number(bIdxStr);
        const cIdx = Number(cIdxStr);
        const branches = k.branches.map((br, bi) => {
          if (bi !== bIdx) return br;
          return {
            ...br,
            clauses: br.clauses.map((cl, ci) => {
              if (ci !== cIdx) return cl;
              if (cl.kind === "var_compare") {
                return side === "left"
                  ? { ...cl, left_expr: `${cl.left_expr}${token}` }
                  : { ...cl, right_expr: `${cl.right_expr}${token}` };
              }
              return { ...cl, text: `${cl.text}${token}` };
            }),
          };
        });
        return { ...n, kind: { ...k, branches } };
      }
      if (k.type === "loop") {
        if (fieldKey === "loop_list" && k.loop_mode.mode === "for_each") {
          return {
            ...n,
            kind: { ...k, loop_mode: { mode: "for_each", list_expr: `${k.loop_mode.list_expr}${token}` } },
          };
        }
        if (fieldKey === "loop_count" && k.loop_mode.mode === "repeat") {
          return {
            ...n,
            kind: { ...k, loop_mode: { mode: "repeat", count_expr: `${k.loop_mode.count_expr}${token}` } },
          };
        }
        if (fieldKey === "loop_collect") {
          return { ...n, kind: { ...k, collect_expr: `${k.collect_expr ?? ""}${token}` } };
        }
      }
      if (k.type === "llm") {
        if (fieldKey === "llm_sys") {
          return { ...n, kind: { ...k, system_prompt: `${k.system_prompt}${token}` } };
        }
        if (fieldKey === "llm_user") {
          return { ...n, kind: { ...k, user_prompt: `${k.user_prompt}${token}` } };
        }
      }
      if (k.type === "human_gate" && fieldKey === "gate_prompt") {
        return { ...n, kind: { ...k, prompt: `${k.prompt}${token}` } };
      }
      if (k.type === "sub_skill" && fieldKey.startsWith("sub_bind:")) {
        const bindKey = fieldKey.slice("sub_bind:".length);
        return {
          ...n,
          kind: {
            ...k,
            input_bindings: {
              ...k.input_bindings,
              [bindKey]: `${k.input_bindings[bindKey] ?? ""}${token}`,
            },
          },
        };
      }
      return n;
    });
  }

  function detachFromLoop() {
    if (!node?.parent_loop_id) return;
    graph = {
      ...graph,
      nodes: graph.nodes.map((n) => (n.id === nodeId ? { ...n, parent_loop_id: null } : n)),
      edges: graph.edges.filter((e) => e.source !== nodeId && e.target !== nodeId),
    };
    onMarkDirty();
  }

  async function selectSubskillTarget(targetSkillId: string) {
    const match = callableSubskills.find((s) => s.id === targetSkillId);
    let initialBindings: Record<string, string> = {};
    let autoPrefix = "";
    if (match) {
      try {
        const pkg = await ptsBridge.loadSkill(match.dir_path);
        for (const inp of pkg.inputs) {
          initialBindings[inp.key] = inp.default_value ?? "";
        }
        if ((pkg.outputs ?? []).length === 1) {
          autoPrefix = pkg.outputs![0].key;
        }
      } catch {
        // Keep empty bindings if child file cannot be read
      }
    }
    mutateNode((n) =>
      n.kind.type === "sub_skill"
        ? {
            ...n,
            label: match ? `调用：${match.name}` : "调用子技能",
            kind: {
              ...n.kind,
              skill_id: targetSkillId,
              input_bindings:
                Object.keys(initialBindings).length > 0 ? initialBindings : n.kind.input_bindings,
              output_prefix: n.kind.output_prefix || autoPrefix,
            },
          }
        : n,
    );
  }

  function addStartVar() {
    mutateNode((n) => {
      if (n.kind.type !== "start") return n;
      const idx = n.kind.inputs.length + 1;
      return {
        ...n,
        kind: {
          ...n.kind,
          inputs: [
            ...n.kind.inputs,
            {
              key: `param_${idx}`,
              label: `参数 ${idx}`,
              var_type: "string",
              example: null,
              default_value: "",
              required: false,
            },
          ],
        },
      };
    });
  }

  function addEndOutput() {
    mutateNode((n) => {
      if (n.kind.type !== "end") return n;
      const idx = n.kind.outputs.length + 1;
      return {
        ...n,
        kind: {
          ...n.kind,
          outputs: [
            ...n.kind.outputs,
            { key: `result_${idx}`, label: `结果 ${idx}`, value_expr: "" },
          ],
        },
      };
    });
  }

  function addConditionBranch() {
    mutateNode((n) => {
      if (n.kind.type !== "condition") return n;
      const idx = n.kind.branches.length + 1;
      const newBr: ConditionBranch = {
        id: `case_${idx}_${Date.now().toString(36).slice(-3)}`,
        label: `分支 ${idx}`,
        logic: "and",
        clauses: [{ kind: "var_compare", left_expr: "", op: "eq", right_expr: "" }],
      };
      return { ...n, kind: { ...n.kind, branches: [...n.kind.branches, newBr] } };
    });
  }

  function addClause(bIdx: number, kind: ConditionClause["kind"]) {
    mutateNode((n) => {
      if (n.kind.type !== "condition") return n;
      const clause: ConditionClause =
        kind === "var_compare"
          ? { kind: "var_compare", left_expr: "", op: "contains", right_expr: "" }
          : { kind: "ui_state_check", check: "window_exists", app: null, uia: null, text: "" };
      return {
        ...n,
        kind: {
          ...n.kind,
          branches: n.kind.branches.map((br, i) =>
            i === bIdx ? { ...br, clauses: [...br.clauses, clause] } : br,
          ),
        },
      };
    });
  }

  function formatJson(val: unknown): string {
    if (val === undefined || val === null) return "null";
    try {
      return JSON.stringify(val, null, 2);
    } catch {
      return String(val);
    }
  }
</script>

<aside class="node-inspector" aria-label="节点属性配置">
  <header class="ins-top">
    <div class="ins-title">
      <Icons name="sliders" size={14} />
      <span>节点属性</span>
      {#if node}
        <span class="node-id-badge mono">{node.id}</span>
      {/if}
    </div>
    <button type="button" class="back-run-btn" onclick={onBackToRun}>
      <Icons name="terminal" size={12} />
      <span>运行控制台</span>
    </button>
  </header>

  {#if !node}
    <div class="empty-ins">未找到选中的节点，请点击画布空白处返回运行控制台。</div>
  {:else}
    <div class="ins-scroll">
      {#if node.parent_loop_id}
        <div class="loop-scope-banner">
          <span>位于循环 <code class="mono">{node.parent_loop_id}</code> 内</span>
          <button type="button" class="mini-add" onclick={detachFromLoop}>
            移出循环
          </button>
        </div>
      {/if}

      <!-- Quick Debug Actions -->
      {#if node.kind.type !== "start" && node.kind.type !== "end" && node.kind.type !== "comment"}
        <div class="debug-row">
          <button
            type="button"
            class="btn-secondary small-btn"
            disabled={replaying}
            onclick={() => onRunSingleNode(node.id)}
            title="仅试跑当前单个节点，快速验证提取/条件/定位结果"
          >
            <Icons name="bolt" size={12} />
            <span>单节点试跑</span>
          </button>
          <button
            type="button"
            class="btn-secondary small-btn"
            disabled={replaying}
            onclick={() => onRunFromNode(node.id)}
            title="从当前节点开始向后运行整条路径"
          >
            <Icons name="play" size={11} />
            <span>从此节点运行</span>
          </button>
        </div>
      {/if}

      <!-- Common Label -->
      <div class="field-block">
        <label class="field-label" for="node-label-input">节点名称</label>
        <input
          id="node-label-input"
          type="text"
          value={node.label}
          oninput={(e) => updateLabel(e.currentTarget.value)}
        />
      </div>

      <!-- Type-specific body -->
      {#if node.kind.type === "start"}
        <div class="sec-head">
          <strong>工作流输入变量</strong>
          <button type="button" class="mini-add" onclick={addStartVar}>+ 添加变量</button>
        </div>
        {#each node.kind.inputs as inp, idx (idx)}
          <div class="sub-card">
            <div class="sub-row">
              <input
                type="text"
                value={inp.key}
                placeholder="变量 key（英文）"
                oninput={(e) => {
                  const v = e.currentTarget.value;
                  mutateNode((n) =>
                    n.kind.type === "start"
                      ? {
                          ...n,
                          kind: {
                            ...n.kind,
                            inputs: n.kind.inputs.map((x, i) => (i === idx ? { ...x, key: v } : x)),
                          },
                        }
                      : n,
                  );
                }}
              />
              <button
                type="button"
                class="icon-del"
                aria-label="删除输入变量"
                onclick={() =>
                  mutateNode((n) =>
                    n.kind.type === "start"
                      ? { ...n, kind: { ...n.kind, inputs: n.kind.inputs.filter((_, i) => i !== idx) } }
                      : n,
                  )}
              >
                <Icons name="x" size={12} />
              </button>
            </div>
            <input
              type="text"
              value={inp.label}
              placeholder="中文显示名称"
              oninput={(e) => {
                const v = e.currentTarget.value;
                mutateNode((n) =>
                  n.kind.type === "start"
                    ? {
                        ...n,
                        kind: {
                          ...n.kind,
                          inputs: n.kind.inputs.map((x, i) => (i === idx ? { ...x, label: v } : x)),
                        },
                      }
                    : n,
                );
              }}
            />
            <input
              type="text"
              value={inp.default_value ?? ""}
              placeholder="默认值（可选）"
              oninput={(e) => {
                const v = e.currentTarget.value;
                mutateNode((n) =>
                  n.kind.type === "start"
                    ? {
                        ...n,
                        kind: {
                          ...n.kind,
                          inputs: n.kind.inputs.map((x, i) =>
                            i === idx ? { ...x, default_value: v || null } : x,
                          ),
                        },
                      }
                    : n,
                );
              }}
            />
          </div>
        {/each}
      {:else if node.kind.type === "end"}
        <div class="sec-head">
          <strong>结构化输出映射 (End Outputs)</strong>
          <button type="button" class="mini-add" onclick={addEndOutput}>+ 添加输出</button>
        </div>
        {#each node.kind.outputs as out, idx (idx)}
          <div class="sub-card">
            <div class="sub-row">
              <input
                type="text"
                value={out.key}
                placeholder="输出字段 key"
                oninput={(e) => {
                  const v = e.currentTarget.value;
                  mutateNode((n) =>
                    n.kind.type === "end"
                      ? {
                          ...n,
                          kind: {
                            ...n.kind,
                            outputs: n.kind.outputs.map((x, i) => (i === idx ? { ...x, key: v } : x)),
                          },
                        }
                      : n,
                  );
                }}
              />
              <button
                type="button"
                class="icon-del"
                aria-label="删除输出"
                onclick={() =>
                  mutateNode((n) =>
                    n.kind.type === "end"
                      ? { ...n, kind: { ...n.kind, outputs: n.kind.outputs.filter((_, i) => i !== idx) } }
                      : n,
                  )}
              >
                <Icons name="x" size={12} />
              </button>
            </div>
            <div class="expr-row">
              <input
                type="text"
                value={out.value_expr}
                placeholder="输出取值（可用右侧按钮选变量）"
                oninput={(e) => {
                  const v = e.currentTarget.value;
                  mutateNode((n) =>
                    n.kind.type === "end"
                      ? {
                          ...n,
                          kind: {
                            ...n.kind,
                            outputs: n.kind.outputs.map((x, i) =>
                              i === idx ? { ...x, value_expr: v } : x,
                            ),
                          },
                        }
                      : n,
                  );
                }}
              />
              <button
                type="button"
                class="var-pick-btn"
                onclick={() =>
                  (varMenuTarget =
                    varMenuTarget === `end_out:${idx}` ? null : `end_out:${idx}`)}
              >
                + 变量
              </button>
            </div>
            {#if varMenuTarget === `end_out:${idx}`}
              <div class="var-picker-pop">
                {#each availableVars as v (v.key)}
                  <button
                    type="button"
                    onclick={() => insertVarToken(`end_out:${idx}`, v.key)}
                  >
                    <span class="mono">{`{{${v.key}}}`}</span>
                    <span>{v.label}</span>
                  </button>
                {/each}
              </div>
            {/if}
          </div>
        {/each}
      {:else if node.kind.type === "ui_action"}
        {@const step = node.kind.step}
        {@const patch = skillPatches[step.id]}
        {#if patch}
          <div class="patch-alert">
            <div class="patch-alert-head">
              <strong>本地示教/自愈补丁生效中</strong>
              <span>{patch.healed_at_iso}</span>
            </div>
            <p class="patch-alert-body">
              当前运行时会重定向至：<code>{patch.new_process || "未知进程"}</code>
              {#if patch.new_title}（{patch.new_title}）{/if}
              · {patch.reason}
            </p>
            <button
              type="button"
              class="patch-reset-btn"
              disabled={replaying}
              onclick={() => onClearPatch(step.id)}
            >
              清除示教补丁（恢复原始定位）
            </button>
          </div>
        {/if}
        {#if step.action.type === "type_text"}
          <div class="field-block">
            <div class="sec-head">
              <label class="field-label" for="ui-type-text">实际输入内容</label>
              <div class="inline-tools">
                <button
                  type="button"
                  class="mini-add"
                  onclick={() =>
                    (varMenuTarget = varMenuTarget === "type_text" ? null : "type_text")}
                >
                  + 插入变量
                </button>
                <button
                  type="button"
                  class="mini-add accent"
                  onclick={() => onPromoteNodeVar(node.id)}
                >
                  设为变量
                </button>
              </div>
            </div>
            <textarea
              id="ui-type-text"
              rows="2"
              value={step.action.text}
              placeholder="输入将要真实键入目标窗口的文本"
              oninput={(e) => {
                const nextText = e.currentTarget.value;
                mutateNode((n) => {
                  if (n.kind.type !== "ui_action") return n;
                  let nextLabel = n.label;
                  if (/输入「[^」]*」/.test(nextLabel)) {
                    const prev = nextText.length > 24 ? `${nextText.slice(0, 24)}…` : nextText;
                    nextLabel = nextLabel.replace(/输入「[^」]*」/, `输入「${prev}」`);
                  }
                  return {
                    ...n,
                    label: nextLabel,
                    kind: {
                      ...n.kind,
                      step: { ...n.kind.step, intent: nextLabel, action: { type: "type_text", text: nextText } },
                    },
                  };
                });
              }}
            ></textarea>
            {#if varMenuTarget === "type_text"}
              <div class="var-picker-pop">
                {#each availableVars as v (v.key)}
                  <button type="button" onclick={() => insertVarToken("type_text", v.key)}>
                    <span class="mono">{`{{${v.key}}}`}</span>
                    <span>{v.label}</span>
                  </button>
                {/each}
              </div>
            {/if}
          </div>
        {:else if step.action.type === "hotkey"}
          <div class="field-block">
            <label class="field-label" for="ui-hotkey">快捷键组合（用 + 分隔）</label>
            <input
              id="ui-hotkey"
              type="text"
              value={step.action.keys.join("+")}
              oninput={(e) => {
                const keys = e.currentTarget.value
                  .split("+")
                  .map((s) => s.trim())
                  .filter(Boolean);
                mutateNode((n) =>
                  n.kind.type === "ui_action" && n.kind.step.action.type === "hotkey"
                    ? {
                        ...n,
                        kind: {
                          ...n.kind,
                          step: {
                            ...n.kind.step,
                            action: {
                              type: "hotkey",
                              keys,
                              allow_desktop: Boolean(n.kind.step.action.allow_desktop),
                            },
                          },
                        },
                      }
                    : n,
                );
              }}
            />
          </div>
          <label class="check-row">
            <input
              type="checkbox"
              checked={Boolean(step.action.allow_desktop)}
              onchange={(e) => {
                const checked = e.currentTarget.checked;
                mutateNode((n) =>
                  n.kind.type === "ui_action" && n.kind.step.action.type === "hotkey"
                    ? {
                        ...n,
                        kind: {
                          ...n.kind,
                          step: {
                            ...n.kind.step,
                            action: {
                              type: "hotkey",
                              keys: n.kind.step.action.keys,
                              allow_desktop: checked,
                            },
                          },
                        },
                      }
                    : n,
                );
              }}
            />
            <span>允许在桌面 / 系统搜索栏直接触发（取消安全拦截）</span>
          </label>
          <p class="field-hint">
            系统搜索框输入后的 <code>Enter</code> / 方向键与 <code>Win</code>/<code>Alt</code>/<code>Ctrl</code> 组合键已自动放行，搜索框按回车后会自动等待目标窗口弹出；其他需在桌面或搜索栏触发的单键可勾选此项。
          </p>
        {:else if step.action.type === "wait"}
          <div class="field-block">
            <label class="field-label" for="ui-wait">等待时长 (毫秒)</label>
            <input
              id="ui-wait"
              type="number"
              min="50"
              step="100"
              value={step.action.ms}
              oninput={(e) => {
                const ms = Math.max(0, Number(e.currentTarget.value) || 0);
                mutateNode((n) =>
                  n.kind.type === "ui_action"
                    ? { ...n, kind: { ...n.kind, step: { ...n.kind.step, action: { type: "wait", ms } } } }
                    : n,
                );
              }}
            />
          </div>
        {/if}

        <div class="field-block">
          <label class="toggle-line">
            <input
              type="checkbox"
              checked={step.safety.level === "confirm_before"}
              onchange={(e) => {
                const checked = e.currentTarget.checked;
                mutateNode((n) =>
                  n.kind.type === "ui_action"
                    ? {
                        ...n,
                        kind: {
                          ...n.kind,
                          step: {
                            ...n.kind.step,
                            safety: checked
                              ? { level: "confirm_before", reason: "已手动设为红灯确认点，执行前暂停确认" }
                              : { level: "safe" },
                          },
                        },
                      }
                    : n,
                );
              }}
            />
            <span>红灯安全门（执行前暂停等待人工确认）</span>
          </label>
        </div>

        {#if thumbnails[step.id]}
          <div class="field-block">
            <span class="field-label">定位参考截图</span>
            <button
              type="button"
              class="thumb-preview-btn"
              onclick={() =>
                onPreviewImage({
                  src: thumbnails[step.id],
                  stepNumber: node.id,
                  caption: node.label,
                })}
            >
              <img src={thumbnails[step.id]} alt={node.label} />
              <span>点击放大查看红框定位</span>
            </button>
          </div>
        {/if}
      {:else if node.kind.type === "extract"}
        {@const ek = node.kind}
        <div class="field-block">
          <label class="field-label" for="ex-src">数据来源</label>
          <select
            id="ex-src"
            value={ek.source}
            onchange={(e) => {
              const source = e.currentTarget.value as ExtractSource;
              mutateNode((n) => (n.kind.type === "extract" ? { ...n, kind: { ...n.kind, source } } : n));
            }}
          >
            <option value="clipboard">系统剪贴板文本</option>
            <option value="window_title">当前前台窗口标题</option>
            <option value="uia_value_or_text">目标 UIA 控件值/文本</option>
            <option value="ocr_region">目标区域离线 WinRT OCR</option>
          </select>
        </div>

        {#if ek.source === "uia_value_or_text" || ek.source === "ocr_region"}
          <div class="field-block">
            <label class="field-label" for="ex-loc">目标控件/窗口（可从已录步骤复用）</label>
            <select
              id="ex-loc"
              value=""
              onchange={(e) => {
                const chosenId = e.currentTarget.value;
                const refNode = uiNodesWithLocators.find((u) => u.id === chosenId);
                if (refNode && refNode.kind.type === "ui_action" && refNode.kind.step.locator) {
                  const clonedLoc = structuredClone(refNode.kind.step.locator);
                  mutateNode((n) =>
                    n.kind.type === "extract" ? { ...n, kind: { ...n.kind, locator: clonedLoc } } : n,
                  );
                }
              }}
            >
              <option value="">
                {ek.locator
                  ? `当前绑定：${ek.locator.app.process}${ek.locator.uia?.name ? ` · ${ek.locator.uia.name}` : ""}`
                  : "默认读取当前焦点控件/窗口（或选步骤绑定）"}
              </option>
              {#each uiNodesWithLocators as u (u.id)}
                <option value={u.id}>复用「{u.label}」的目标控件</option>
              {/each}
            </select>
          </div>
        {/if}

        <div class="field-block">
          <label class="field-label" for="ex-save">保存为变量名 (save_as)</label>
          <input
            id="ex-save"
            type="text"
            class="mono"
            value={ek.save_as}
            placeholder="例如 extracted_text"
            oninput={(e) => {
              const save_as = e.currentTarget.value;
              mutateNode((n) => (n.kind.type === "extract" ? { ...n, kind: { ...n.kind, save_as } } : n));
            }}
          />
        </div>

        <div class="field-block">
          <label class="field-label" for="ex-regex">可选正则提取（留空则保留原文）</label>
          <input
            id="ex-regex"
            type="text"
            class="mono"
            value={ek.pattern ?? ""}
            placeholder="例如：(\d+)"
            oninput={(e) => {
              const pattern = e.currentTarget.value || null;
              mutateNode((n) => (n.kind.type === "extract" ? { ...n, kind: { ...n.kind, pattern } } : n));
            }}
          />
        </div>
      {:else if node.kind.type === "transform"}
        {@const tk = node.kind}
        <div class="field-block">
          <label class="field-label" for="tx-mode">变换方式</label>
          <select
            id="tx-mode"
            value={tk.mode}
            onchange={(e) => {
              const mode = e.currentTarget.value as TransformMode;
              mutateNode((n) => (n.kind.type === "transform" ? { ...n, kind: { ...n.kind, mode } } : n));
            }}
          >
            <option value="template">文本模板拼接</option>
            <option value="regex_extract">正则表达式提取</option>
            <option value="json_path">JSON 路径取值</option>
            <option value="split_list">按分隔符拆分为列表</option>
          </select>
        </div>

        <div class="field-block">
          <div class="sec-head">
            <label class="field-label" for="tx-expr">输入表达式</label>
            <button
              type="button"
              class="mini-add"
              onclick={() =>
                (varMenuTarget = varMenuTarget === "transform_expr" ? null : "transform_expr")}
            >
              + 插入变量
            </button>
          </div>
          <textarea
            id="tx-expr"
            rows="2"
            value={tk.expr}
            placeholder="输入内容或点击上方按钮插入变量"
            oninput={(e) => {
              const expr = e.currentTarget.value;
              mutateNode((n) => (n.kind.type === "transform" ? { ...n, kind: { ...n.kind, expr } } : n));
            }}
          ></textarea>
          {#if varMenuTarget === "transform_expr"}
            <div class="var-picker-pop">
              {#each availableVars as v (v.key)}
                <button type="button" onclick={() => insertVarToken("transform_expr", v.key)}>
                  <span class="mono">{`{{${v.key}}}`}</span>
                  <span>{v.label}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>

        {#if tk.mode !== "template"}
          <div class="field-block">
            <label class="field-label" for="tx-pat">
              {tk.mode === "regex_extract"
                ? "正则表达式"
                : tk.mode === "json_path"
                  ? "JSON 路径（如 data.items.0.name）"
                  : "列表分隔符（留空默认按换行拆分）"}
            </label>
            <input
              id="tx-pat"
              type="text"
              class="mono"
              value={tk.pattern ?? ""}
              oninput={(e) => {
                const pattern = e.currentTarget.value || null;
                mutateNode((n) => (n.kind.type === "transform" ? { ...n, kind: { ...n.kind, pattern } } : n));
              }}
            />
          </div>
        {/if}

        <div class="field-block">
          <label class="field-label" for="tx-save">输出变量名 (save_as)</label>
          <input
            id="tx-save"
            type="text"
            class="mono"
            value={tk.save_as}
            oninput={(e) => {
              const save_as = e.currentTarget.value;
              mutateNode((n) => (n.kind.type === "transform" ? { ...n, kind: { ...n.kind, save_as } } : n));
            }}
          />
        </div>
      {:else if node.kind.type === "condition"}
        <div class="sec-head">
          <strong>条件分支（未命中则走 Else）</strong>
          <button type="button" class="mini-add" onclick={addConditionBranch}>+ 添加分支</button>
        </div>

        {#each node.kind.branches as br, bIdx (br.id)}
          <div class="sub-card">
            <div class="sub-row">
              <input
                type="text"
                value={br.label}
                placeholder="分支名称"
                oninput={(e) => {
                  const lbl = e.currentTarget.value;
                  mutateNode((n) =>
                    n.kind.type === "condition"
                      ? {
                          ...n,
                          kind: {
                            ...n.kind,
                            branches: n.kind.branches.map((b, i) =>
                              i === bIdx ? { ...b, label: lbl } : b,
                            ),
                          },
                        }
                      : n,
                  );
                }}
              />
              <select
                class="compact-sel"
                value={br.logic}
                onchange={(e) => {
                  const logic = e.currentTarget.value as "and" | "or";
                  mutateNode((n) =>
                    n.kind.type === "condition"
                      ? {
                          ...n,
                          kind: {
                            ...n.kind,
                            branches: n.kind.branches.map((b, i) =>
                              i === bIdx ? { ...b, logic } : b,
                            ),
                          },
                        }
                      : n,
                  );
                }}
              >
                <option value="and">满足全部 (AND)</option>
                <option value="or">满足任一 (OR)</option>
              </select>
              <button
                type="button"
                class="icon-del"
                aria-label="删除分支"
                onclick={() =>
                  mutateNode((n) =>
                    n.kind.type === "condition"
                      ? {
                          ...n,
                          kind: {
                            ...n.kind,
                            branches: n.kind.branches.filter((_, i) => i !== bIdx),
                          },
                        }
                      : n,
                  )}
              >
                <Icons name="x" size={12} />
              </button>
            </div>

            {#each br.clauses as cl, cIdx (cIdx)}
              <div class="clause-box">
                {#if cl.kind === "var_compare"}
                  <div class="expr-row">
                    <input
                      type="text"
                      value={cl.left_expr}
                      placeholder="左侧值（点右侧选变量）"
                      oninput={(e) => {
                        const val = e.currentTarget.value;
                        mutateNode((n) =>
                          n.kind.type === "condition"
                            ? {
                                ...n,
                                kind: {
                                  ...n.kind,
                                  branches: n.kind.branches.map((b, bi) =>
                                    bi !== bIdx
                                      ? b
                                      : {
                                          ...b,
                                          clauses: b.clauses.map((c, ci) =>
                                            ci === cIdx && c.kind === "var_compare"
                                              ? { ...c, left_expr: val }
                                              : c,
                                          ),
                                        },
                                  ),
                                },
                              }
                            : n,
                        );
                      }}
                    />
                    <button
                      type="button"
                      class="var-pick-btn"
                      onclick={() =>
                        (varMenuTarget =
                          varMenuTarget === `cond:${bIdx}:${cIdx}:left`
                            ? null
                            : `cond:${bIdx}:${cIdx}:left`)}
                    >
                      + 变量
                    </button>
                  </div>
                  {#if varMenuTarget === `cond:${bIdx}:${cIdx}:left`}
                    <div class="var-picker-pop">
                      {#each availableVars as v (v.key)}
                        <button
                          type="button"
                          onclick={() => insertVarToken(`cond:${bIdx}:${cIdx}:left`, v.key)}
                        >
                          <span class="mono">{`{{${v.key}}}`}</span>
                          <span>{v.label}</span>
                        </button>
                      {/each}
                    </div>
                  {/if}

                  <select
                    value={cl.op}
                    onchange={(e) => {
                      const op = e.currentTarget.value as CompareOp;
                      mutateNode((n) =>
                        n.kind.type === "condition"
                          ? {
                              ...n,
                              kind: {
                                ...n.kind,
                                branches: n.kind.branches.map((b, bi) =>
                                  bi !== bIdx
                                    ? b
                                    : {
                                        ...b,
                                        clauses: b.clauses.map((c, ci) =>
                                          ci === cIdx && c.kind === "var_compare"
                                            ? { ...c, op }
                                            : c,
                                        ),
                                      },
                                ),
                              },
                            }
                          : n,
                      );
                    }}
                  >
                    <option value="eq">等于 (==)</option>
                    <option value="neq">不等于 (!=)</option>
                    <option value="contains">包含</option>
                    <option value="not_contains">不包含</option>
                    <option value="gt">大于 (&gt;)</option>
                    <option value="lt">小于 (&lt;)</option>
                    <option value="empty">为空</option>
                    <option value="not_empty">不为空</option>
                    <option value="regex_match">正则匹配</option>
                  </select>

                  {#if cl.op !== "empty" && cl.op !== "not_empty"}
                    <input
                      type="text"
                      value={cl.right_expr}
                      placeholder="对比目标值"
                      oninput={(e) => {
                        const val = e.currentTarget.value;
                        mutateNode((n) =>
                          n.kind.type === "condition"
                            ? {
                                ...n,
                                kind: {
                                  ...n.kind,
                                  branches: n.kind.branches.map((b, bi) =>
                                    bi !== bIdx
                                      ? b
                                      : {
                                          ...b,
                                          clauses: b.clauses.map((c, ci) =>
                                            ci === cIdx && c.kind === "var_compare"
                                              ? { ...c, right_expr: val }
                                              : c,
                                          ),
                                        },
                                  ),
                                },
                              }
                            : n,
                        );
                      }}
                    />
                  {/if}
                {:else}
                  <select
                    value={cl.check}
                    onchange={(e) => {
                      const check = e.currentTarget.value as UiCheckKind;
                      mutateNode((n) =>
                        n.kind.type === "condition"
                          ? {
                              ...n,
                              kind: {
                                ...n.kind,
                                branches: n.kind.branches.map((b, bi) =>
                                  bi !== bIdx
                                    ? b
                                    : {
                                        ...b,
                                        clauses: b.clauses.map((c, ci) =>
                                          ci === cIdx && c.kind === "ui_state_check"
                                            ? { ...c, check }
                                            : c,
                                        ),
                                      },
                                ),
                              },
                            }
                          : n,
                      );
                    }}
                  >
                    <option value="window_exists">目标窗口存在</option>
                    <option value="uia_exists">目标 UIA 控件存在</option>
                    <option value="ocr_contains">屏幕 OCR 包含文本</option>
                  </select>
                  <select
                    value=""
                    onchange={(e) => {
                      const refNode = uiNodesWithLocators.find((u) => u.id === e.currentTarget.value);
                      if (refNode && refNode.kind.type === "ui_action" && refNode.kind.step.locator) {
                        const loc = structuredClone(refNode.kind.step.locator);
                        mutateNode((n) =>
                          n.kind.type === "condition"
                            ? {
                                ...n,
                                kind: {
                                  ...n.kind,
                                  branches: n.kind.branches.map((b, bi) =>
                                    bi !== bIdx
                                      ? b
                                      : {
                                          ...b,
                                          clauses: b.clauses.map((c, ci) =>
                                            ci === cIdx && c.kind === "ui_state_check"
                                              ? { ...c, app: loc.app, uia: loc.uia ?? null }
                                              : c,
                                          ),
                                        },
                                  ),
                                },
                              }
                            : n,
                        );
                      }
                    }}
                  >
                    <option value="">
                      {cl.app ? `窗口：${cl.app.process}` : "选择已录步骤绑定窗口/控件（可选）"}
                    </option>
                    {#each uiNodesWithLocators as u (u.id)}
                      <option value={u.id}>绑定「{u.label}」的窗口控件</option>
                    {/each}
                  </select>
                  {#if cl.check === "ocr_contains"}
                    <input
                      type="text"
                      value={cl.text}
                      placeholder="预期屏幕出现的关键字"
                      oninput={(e) => {
                        const val = e.currentTarget.value;
                        mutateNode((n) =>
                          n.kind.type === "condition"
                            ? {
                                ...n,
                                kind: {
                                  ...n.kind,
                                  branches: n.kind.branches.map((b, bi) =>
                                    bi !== bIdx
                                      ? b
                                      : {
                                          ...b,
                                          clauses: b.clauses.map((c, ci) =>
                                            ci === cIdx && c.kind === "ui_state_check"
                                              ? { ...c, text: val }
                                              : c,
                                          ),
                                        },
                                  ),
                                },
                              }
                            : n,
                        );
                      }}
                    />
                  {/if}
                {/if}
              </div>
            {/each}

            <div class="clause-actions">
              <button type="button" class="mini-add" onclick={() => addClause(bIdx, "var_compare")}>
                + 变量条件
              </button>
              <button type="button" class="mini-add" onclick={() => addClause(bIdx, "ui_state_check")}>
                + 屏幕状态条件
              </button>
              {#if onRecordFromPort}
                <button
                  type="button"
                  class="mini-add accent"
                  disabled={replaying}
                  onclick={() => onRecordFromPort(node.id, br.id, node.parent_loop_id ?? null)}
                  title="从此条件分支端口直接局部录演一段桌面步骤"
                >
                  从此分支插录
                </button>
              {/if}
            </div>
          </div>
        {/each}
        {#if onRecordFromPort}
          <div class="else-branch-bar">
            <span class="field-hint">Else 兜底分支也可直接录演补全步骤：</span>
            <button
              type="button"
              class="mini-add accent"
              disabled={replaying}
              onclick={() => onRecordFromPort(node.id, "else", node.parent_loop_id ?? null)}
            >
              在 Else 分支插录
            </button>
          </div>
        {/if}
      {:else if node.kind.type === "loop"}
        <div class="field-block">
          <label class="field-label" for="loop-mode">循环方式</label>
          <select
            id="loop-mode"
            value={node.kind.loop_mode.mode}
            onchange={(e) => {
              const mode = e.currentTarget.value as "for_each" | "repeat";
              mutateNode((n) =>
                n.kind.type === "loop"
                  ? {
                      ...n,
                      kind: {
                        ...n.kind,
                        loop_mode:
                          mode === "for_each"
                            ? { mode: "for_each", list_expr: "" }
                            : { mode: "repeat", count_expr: "3" },
                      },
                    }
                  : n,
              );
            }}
          >
            <option value="repeat">固定次数重复 (Repeat)</option>
            <option value="for_each">遍历列表 / 按行遍历 (ForEach)</option>
          </select>
        </div>

        {#if node.kind.loop_mode.mode === "for_each"}
          <div class="field-block">
            <div class="sec-head">
              <label class="field-label" for="loop-list">待遍历列表（JSON 数组或逗号/换行文本）</label>
              <button
                type="button"
                class="mini-add"
                onclick={() => (varMenuTarget = varMenuTarget === "loop_list" ? null : "loop_list")}
              >
                + 插入变量
              </button>
            </div>
            <input
              id="loop-list"
              type="text"
              value={node.kind.loop_mode.list_expr}
              placeholder="例如 a, b, c 或点击右侧选变量"
              oninput={(e) => {
                const v = e.currentTarget.value;
                mutateNode((n) =>
                  n.kind.type === "loop"
                    ? { ...n, kind: { ...n.kind, loop_mode: { mode: "for_each", list_expr: v } } }
                    : n,
                );
              }}
            />
            {#if varMenuTarget === "loop_list"}
              <div class="var-picker-pop">
                {#each availableVars as v (v.key)}
                  <button type="button" onclick={() => insertVarToken("loop_list", v.key)}>
                    <span class="mono">{`{{${v.key}}}`}</span>
                    <span>{v.label}</span>
                  </button>
                {/each}
              </div>
            {/if}
          </div>
        {:else}
          <div class="field-block">
            <div class="sec-head">
              <label class="field-label" for="loop-count">重复次数表达式</label>
              <button
                type="button"
                class="mini-add"
                onclick={() => (varMenuTarget = varMenuTarget === "loop_count" ? null : "loop_count")}
              >
                + 插入变量
              </button>
            </div>
            <input
              id="loop-count"
              type="text"
              value={node.kind.loop_mode.count_expr}
              oninput={(e) => {
                const v = e.currentTarget.value;
                mutateNode((n) =>
                  n.kind.type === "loop"
                    ? { ...n, kind: { ...n.kind, loop_mode: { mode: "repeat", count_expr: v } } }
                    : n,
                );
              }}
            />
            {#if varMenuTarget === "loop_count"}
              <div class="var-picker-pop">
                {#each availableVars as v (v.key)}
                  <button type="button" onclick={() => insertVarToken("loop_count", v.key)}>
                    <span class="mono">{`{{${v.key}}}`}</span>
                    <span>{v.label}</span>
                  </button>
                {/each}
              </div>
            {/if}
          </div>
        {/if}

        <div class="two-col">
          <div class="field-block">
            <label class="field-label" for="loop-item-var">当前项变量名</label>
            <input
              id="loop-item-var"
              class="mono"
              type="text"
              value={node.kind.item_var}
              oninput={(e) => {
                const v = e.currentTarget.value;
                mutateNode((n) => (n.kind.type === "loop" ? { ...n, kind: { ...n.kind, item_var: v } } : n));
              }}
            />
          </div>
          <div class="field-block">
            <label class="field-label" for="loop-idx-var">索引变量名</label>
            <input
              id="loop-idx-var"
              class="mono"
              type="text"
              value={node.kind.index_var}
              oninput={(e) => {
                const v = e.currentTarget.value;
                mutateNode((n) => (n.kind.type === "loop" ? { ...n, kind: { ...n.kind, index_var: v } } : n));
              }}
            />
          </div>
        </div>

        <div class="two-col">
          <div class="field-block">
            <label class="field-label" for="loop-max">最大安全次数</label>
            <input
              id="loop-max"
              type="number"
              min="1"
              max="200"
              value={node.kind.max_iterations}
              oninput={(e) => {
                const val = Math.max(1, Number(e.currentTarget.value) || 20);
                mutateNode((n) => (n.kind.type === "loop" ? { ...n, kind: { ...n.kind, max_iterations: val } } : n));
              }}
            />
          </div>
          <div class="field-block">
            <label class="field-label" for="loop-save">汇总结果存为</label>
            <input
              id="loop-save"
              class="mono"
              type="text"
              value={node.kind.save_as ?? ""}
              oninput={(e) => {
                const v = e.currentTarget.value.trim();
                mutateNode((n) =>
                  n.kind.type === "loop" ? { ...n, kind: { ...n.kind, save_as: v || null } } : n,
                );
              }}
            />
          </div>
        </div>

        <div class="field-block">
          <div class="sec-head">
            <label class="field-label" for="loop-collect">每次迭代收集表达式（可选）</label>
            <button
              type="button"
              class="mini-add"
              onclick={() => (varMenuTarget = varMenuTarget === "loop_collect" ? null : "loop_collect")}
            >
              + 插入变量
            </button>
          </div>
          <input
            id="loop-collect"
            type="text"
            value={node.kind.collect_expr ?? ""}
            placeholder="留空则不收集；可填内部某节点产出的变量"
            oninput={(e) => {
              const v = e.currentTarget.value;
              mutateNode((n) =>
                n.kind.type === "loop" ? { ...n, kind: { ...n.kind, collect_expr: v || null } } : n,
              );
            }}
          />
          {#if varMenuTarget === "loop_collect"}
            <div class="var-picker-pop">
              {#each availableVars as v (v.key)}
                <button type="button" onclick={() => insertVarToken("loop_collect", v.key)}>
                  <span class="mono">{`{{${v.key}}}`}</span>
                  <span>{v.label}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {:else if node.kind.type === "llm"}
        <div class="field-block">
          <div class="sec-head">
            <label class="field-label" for="llm-sys">系统提示词 (System Prompt)</label>
            <button
              type="button"
              class="mini-add"
              onclick={() => (varMenuTarget = varMenuTarget === "llm_sys" ? null : "llm_sys")}
            >
              + 插入变量
            </button>
          </div>
          <textarea
            id="llm-sys"
            rows="2"
            value={node.kind.system_prompt}
            oninput={(e) => {
              const v = e.currentTarget.value;
              mutateNode((n) => (n.kind.type === "llm" ? { ...n, kind: { ...n.kind, system_prompt: v } } : n));
            }}
          ></textarea>
          {#if varMenuTarget === "llm_sys"}
            <div class="var-picker-pop">
              {#each availableVars as v (v.key)}
                <button type="button" onclick={() => insertVarToken("llm_sys", v.key)}>
                  <span class="mono">{`{{${v.key}}}`}</span>
                  <span>{v.label}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>

        <div class="field-block">
          <div class="sec-head">
            <label class="field-label" for="llm-user">用户提示词 (User Prompt)</label>
            <button
              type="button"
              class="mini-add"
              onclick={() => (varMenuTarget = varMenuTarget === "llm_user" ? null : "llm_user")}
            >
              + 插入变量
            </button>
          </div>
          <textarea
            id="llm-user"
            rows="4"
            value={node.kind.user_prompt}
            placeholder="描述推理或信息提取任务，可用上方按钮插入上游变量"
            oninput={(e) => {
              const v = e.currentTarget.value;
              mutateNode((n) => (n.kind.type === "llm" ? { ...n, kind: { ...n.kind, user_prompt: v } } : n));
            }}
          ></textarea>
          {#if varMenuTarget === "llm_user"}
            <div class="var-picker-pop">
              {#each availableVars as v (v.key)}
                <button type="button" onclick={() => insertVarToken("llm_user", v.key)}>
                  <span class="mono">{`{{${v.key}}}`}</span>
                  <span>{v.label}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>

        <div class="field-block">
          <label class="field-label" for="llm-fmt">输出格式</label>
          <select
            id="llm-fmt"
            value={node.kind.response_format}
            onchange={(e) => {
              const fmt = e.currentTarget.value as "text" | "json_schema";
              mutateNode((n) =>
                n.kind.type === "llm" ? { ...n, kind: { ...n.kind, response_format: fmt } } : n,
              );
            }}
          >
            <option value="text">纯文本回复</option>
            <option value="json_schema">结构化 JSON 字段拆解</option>
          </select>
        </div>

        <div class="field-block">
          <label class="field-label" for="llm-outvars">输出变量名（英文逗号分隔）</label>
          <input
            id="llm-outvars"
            class="mono"
            type="text"
            value={node.kind.output_vars.join(", ")}
            placeholder="例如 summary 或 title, price"
            oninput={(e) => {
              const arr = e.currentTarget.value
                .split(",")
                .map((x) => x.trim())
                .filter(Boolean);
              mutateNode((n) =>
                n.kind.type === "llm" ? { ...n, kind: { ...n.kind, output_vars: arr } } : n,
              );
            }}
          />
          <p class="field-hint">
            纯文本模式下首个变量名保存完整回复；JSON 模式下每个字段名按 key 自动解包为工作流变量。
          </p>
        </div>

        <label class="check-row">
          <input
            type="checkbox"
            checked={node.kind.use_vision_screenshot}
            onchange={(e) => {
              const checked = e.currentTarget.checked;
              mutateNode((n) =>
                n.kind.type === "llm"
                  ? { ...n, kind: { ...n.kind, use_vision_screenshot: checked } }
                  : n,
              );
            }}
          />
          <span>截取当前前台窗口屏幕发给多模态视觉大模型</span>
        </label>
      {:else if node.kind.type === "human_gate"}
        <div class="field-block">
          <label class="field-label" for="gate-mode">人工介入模式</label>
          <select
            id="gate-mode"
            value={node.kind.mode}
            onchange={(e) => {
              const mode = e.currentTarget.value as "approve" | "input_vars";
              mutateNode((n) => (n.kind.type === "human_gate" ? { ...n, kind: { ...n.kind, mode } } : n));
            }}
          >
            <option value="approve">确认卡点（继续 / 中止）</option>
            <option value="input_vars">表单输入（运行时弹窗填写变量）</option>
          </select>
        </div>

        <div class="field-block">
          <div class="sec-head">
            <label class="field-label" for="gate-prompt">弹窗提示说明</label>
            <button
              type="button"
              class="mini-add"
              onclick={() => (varMenuTarget = varMenuTarget === "gate_prompt" ? null : "gate_prompt")}
            >
              + 插入变量
            </button>
          </div>
          <textarea
            id="gate-prompt"
            rows="3"
            value={node.kind.prompt}
            oninput={(e) => {
              const v = e.currentTarget.value;
              mutateNode((n) => (n.kind.type === "human_gate" ? { ...n, kind: { ...n.kind, prompt: v } } : n));
            }}
          ></textarea>
          {#if varMenuTarget === "gate_prompt"}
            <div class="var-picker-pop">
              {#each availableVars as v (v.key)}
                <button type="button" onclick={() => insertVarToken("gate_prompt", v.key)}>
                  <span class="mono">{`{{${v.key}}}`}</span>
                  <span>{v.label}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>

        {#if node.kind.mode === "input_vars"}
          <div class="sec-head">
            <span class="field-label">需现场填写的变量字段</span>
            <button
              type="button"
              class="mini-add"
              onclick={() => {
                mutateNode((n) => {
                  if (n.kind.type !== "human_gate") return n;
                  const idx = n.kind.input_fields.length + 1;
                  return {
                    ...n,
                    kind: {
                      ...n.kind,
                      input_fields: [
                        ...n.kind.input_fields,
                        {
                          key: `manual_${idx}`,
                          label: `确认项 ${idx}`,
                          var_type: "string",
                          example: null,
                          default_value: "",
                          required: true,
                        },
                      ],
                    },
                  };
                });
              }}
            >
              + 添加字段
            </button>
          </div>
          {#each node.kind.input_fields as fld, fIdx (fIdx)}
            <div class="sub-card">
              <div class="two-col">
                <input
                  type="text"
                  class="mono"
                  value={fld.key}
                  placeholder="变量 key"
                  oninput={(e) => {
                    const val = e.currentTarget.value;
                    mutateNode((n) =>
                      n.kind.type === "human_gate"
                        ? {
                            ...n,
                            kind: {
                              ...n.kind,
                              input_fields: n.kind.input_fields.map((x, i) =>
                                i === fIdx ? { ...x, key: val } : x,
                              ),
                            },
                          }
                        : n,
                    );
                  }}
                />
                <input
                  type="text"
                  value={fld.label}
                  placeholder="显示标题"
                  oninput={(e) => {
                    const val = e.currentTarget.value;
                    mutateNode((n) =>
                      n.kind.type === "human_gate"
                        ? {
                            ...n,
                            kind: {
                              ...n.kind,
                              input_fields: n.kind.input_fields.map((x, i) =>
                                i === fIdx ? { ...x, label: val } : x,
                              ),
                            },
                          }
                        : n,
                    );
                  }}
                />
              </div>
              <div class="two-col">
                <select
                  value={fld.var_type}
                  onchange={(e) => {
                    const vt = e.currentTarget.value as WorkflowVarType;
                    mutateNode((n) =>
                      n.kind.type === "human_gate"
                        ? {
                            ...n,
                            kind: {
                              ...n.kind,
                              input_fields: n.kind.input_fields.map((x, i) =>
                                i === fIdx ? { ...x, var_type: vt } : x,
                              ),
                            },
                          }
                        : n,
                    );
                  }}
                >
                  <option value="string">文本</option>
                  <option value="number">数字</option>
                  <option value="boolean">布尔</option>
                  <option value="list">列表</option>
                </select>
                <button
                  type="button"
                  class="mini-del"
                  onclick={() =>
                    mutateNode((n) =>
                      n.kind.type === "human_gate"
                        ? {
                            ...n,
                            kind: {
                              ...n.kind,
                              input_fields: n.kind.input_fields.filter((_, i) => i !== fIdx),
                            },
                          }
                        : n,
                    )}
                >
                  移除字段
                </button>
              </div>
            </div>
          {/each}
        {/if}
      {:else if node.kind.type === "sub_skill"}
        <div class="field-block">
          <label class="field-label" for="sub-target">目标子技能</label>
          <select
            id="sub-target"
            value={node.kind.skill_id}
            onchange={(e) => selectSubskillTarget(e.currentTarget.value)}
          >
            <option value="">-- 请选择已保存的 Skill --</option>
            {#each callableSubskills as s (s.id)}
              <option value={s.id}>{s.name}{s.archived ? " [已归档]" : ""} ({s.id})</option>
            {/each}
          </select>
        </div>

        <div class="field-block">
          <label class="field-label" for="sub-prefix">输出变量前缀 / 别名</label>
          <input
            id="sub-prefix"
            class="mono"
            type="text"
            value={node.kind.output_prefix}
            placeholder="例如 sub_result"
            oninput={(e) => {
              const v = e.currentTarget.value;
              mutateNode((n) =>
                n.kind.type === "sub_skill" ? { ...n, kind: { ...n.kind, output_prefix: v } } : n,
              );
            }}
          />
          {#if subskillMeta && subskillMeta.outputs.length > 0}
            <p class="field-hint">
              子技能包含输出：{subskillMeta.outputs.map((o) => o.key).join("、")}（下游可通过 <code class="mono">{`{{${node.kind.output_prefix || "sub"}.字段}}`}</code> 引用）
            </p>
          {/if}
        </div>

        <div class="sec-head">
          <span class="field-label">子技能入参映射</span>
          <button
            type="button"
            class="mini-add"
            onclick={() => {
              const key = `arg_${Object.keys(node.kind.type === "sub_skill" ? node.kind.input_bindings : {}).length + 1}`;
              mutateNode((n) =>
                n.kind.type === "sub_skill"
                  ? { ...n, kind: { ...n.kind, input_bindings: { ...n.kind.input_bindings, [key]: "" } } }
                  : n,
              );
            }}
          >
            + 添加绑定
          </button>
        </div>
        {#each Object.entries(node.kind.input_bindings) as [bKey, bVal] (bKey)}
          <div class="sub-card">
            <div class="sub-row">
              <span class="mono key-badge">{bKey}</span>
              <button
                type="button"
                class="mini-del"
                onclick={() =>
                  mutateNode((n) => {
                    if (n.kind.type !== "sub_skill") return n;
                    const copy = { ...n.kind.input_bindings };
                    delete copy[bKey];
                    return { ...n, kind: { ...n.kind, input_bindings: copy } };
                  })}
              >
                <Icons name="x" size={12} />
              </button>
            </div>
            <div class="expr-row">
              <input
                type="text"
                value={bVal}
                placeholder="静态值或点击右侧按钮引入上游变量"
                oninput={(e) => {
                  const v = e.currentTarget.value;
                  mutateNode((n) =>
                    n.kind.type === "sub_skill"
                      ? {
                          ...n,
                          kind: { ...n.kind, input_bindings: { ...n.kind.input_bindings, [bKey]: v } },
                        }
                      : n,
                  );
                }}
              />
              <button
                type="button"
                class="var-pick-btn"
                onclick={() =>
                  (varMenuTarget =
                    varMenuTarget === `sub_bind:${bKey}` ? null : `sub_bind:${bKey}`)}
              >
                + 变量
              </button>
            </div>
            {#if varMenuTarget === `sub_bind:${bKey}`}
              <div class="var-picker-pop">
                {#each availableVars as v (v.key)}
                  <button type="button" onclick={() => insertVarToken(`sub_bind:${bKey}`, v.key)}>
                    <span class="mono">{`{{${v.key}}}`}</span>
                    <span>{v.label}</span>
                  </button>
                {/each}
              </div>
            {/if}
          </div>
        {/each}
      {:else if node.kind.type === "comment"}
        <div class="field-block">
          <label class="field-label" for="comment-note-input">注释内容</label>
          <textarea
            id="comment-note-input"
            rows="6"
            value={node.kind.note}
            placeholder="记录流程设计意图、参数说明或注意事项…"
            oninput={(e) => {
              const v = e.currentTarget.value;
              mutateNode((n) =>
                n.kind.type === "comment" ? { ...n, kind: { ...n.kind, note: v } } : n,
              );
            }}
          ></textarea>
          <p class="field-hint">
            此节点仅用于画布文档注释与 `SKILL.md` 说明导出，没有连线端口；运行或预演工作流时会被完全忽略，不计入步数，也不触发任何操作。
          </p>
        </div>
      {/if}

      <!-- Common Error Policy -->
      {#if node.kind.type !== "start" && node.kind.type !== "end" && node.kind.type !== "comment"}
        <div class="field-block">
          <label class="field-label" for="err-pol">异常处理策略</label>
          <select
            id="err-pol"
            value={node.error_policy.strategy}
            onchange={(e) => updateErrorPolicy(e.currentTarget.value as NodeErrorPolicy["strategy"])}
          >
            <option value="fail_or_teach">默认（UI 节点进入 Tier 4 示教）</option>
            <option value="retry">自动重试（失败后间隔重试）</option>
            <option value="error_branch">走异常分支（暴露 on_error 端口）</option>
            <option value="skip">忽略异常并继续后续节点</option>
          </select>
        </div>
      {/if}

      <!-- Live I/O Snapshot -->
      {#if runState && runState.status !== "idle"}
        <div class="snapshot-card">
          <div class="snap-head">
            <strong>最近一次运行快照</strong>
            <span class="mono">{runState.tier || runState.status} · {runState.latency_ms} ms</span>
          </div>
          <p class="snap-detail">{runState.detail}</p>
          {#if runState.inputs_snapshot !== undefined}
            <div class="snap-label">Inputs</div>
            <pre class="snap-json mono">{formatJson(runState.inputs_snapshot)}</pre>
          {/if}
          {#if runState.outputs_snapshot !== undefined}
            <div class="snap-label">Outputs</div>
            <pre class="snap-json mono">{formatJson(runState.outputs_snapshot)}</pre>
          {/if}
        </div>
      {/if}
    </div>
  {/if}
</aside>

<style>
  .node-inspector {
    background: var(--bg-rail);
    border-left: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }

  .ins-top {
    padding: 12px 14px;
    border-bottom: 1px solid var(--border);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .ins-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12.5px;
    font-weight: 700;
    color: var(--ink);
    min-width: 0;
  }

  .node-id-badge {
    font-size: 10.5px;
    padding: 1px 6px;
    border-radius: 5px;
    background: var(--bg-subtle);
    color: var(--ink-muted);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .back-run-btn {
    height: 26px;
    padding: 0 9px;
    border-radius: var(--radius-xs);
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    color: var(--ink-secondary);
    font-size: 11px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
  }

  .back-run-btn:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .ins-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .empty-ins {
    padding: 20px;
    font-size: 12px;
    color: var(--ink-muted);
  }

  .debug-row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .small-btn {
    height: 29px;
    font-size: 11.5px;
    justify-content: center;
  }

  .field-block {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .field-label {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--ink-secondary);
  }

  .sec-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-size: 12px;
    color: var(--ink);
  }

  .inline-tools {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  input,
  textarea,
  select {
    width: 100%;
    padding: 7px 9px;
    border-radius: var(--radius-xs);
    border: 1px solid var(--border-strong);
    background: var(--bg-surface);
    color: var(--ink);
    font-size: 12px;
    font-family: inherit;
  }

  input:focus,
  textarea:focus,
  select:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 2px var(--ring);
  }

  .mini-add {
    font-size: 11px;
    font-weight: 600;
    padding: 2px 7px;
    border-radius: 5px;
    background: var(--bg-subtle);
    color: var(--ink-secondary);
  }

  .mini-add:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .mini-add.accent {
    background: var(--var-soft);
    color: var(--var-ink);
  }

  .sub-card {
    background: var(--bg-surface);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 9px;
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .sub-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .compact-sel {
    width: auto;
    min-width: 106px;
    padding: 5px 6px;
    font-size: 11px;
  }

  .icon-del {
    width: 24px;
    height: 24px;
    border-radius: 5px;
    color: var(--ink-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .icon-del:hover {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .expr-row {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .var-pick-btn {
    height: 30px;
    padding: 0 8px;
    border-radius: var(--radius-xs);
    background: var(--var-soft);
    border: 1px solid var(--var-border);
    color: var(--var-ink);
    font-size: 11px;
    font-weight: 600;
    flex-shrink: 0;
  }

  .var-picker-pop {
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-xs);
    padding: 4px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 160px;
    overflow-y: auto;
  }

  .var-picker-pop button {
    padding: 5px 7px;
    border-radius: 4px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 11px;
    color: var(--ink-secondary);
    text-align: left;
  }

  .var-picker-pop button:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .clause-box {
    padding: 7px;
    border-radius: var(--radius-xs);
    background: var(--bg-subtle);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .clause-actions {
    display: flex;
    gap: 6px;
  }

  .toggle-line {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    color: var(--ink-secondary);
    cursor: pointer;
  }

  .toggle-line input {
    width: auto;
  }

  .thumb-preview-btn {
    border: 1px solid var(--border);
    border-radius: var(--radius-xs);
    padding: 6px;
    background: var(--bg-surface);
    display: flex;
    flex-direction: column;
    gap: 5px;
    align-items: flex-start;
  }

  .thumb-preview-btn img {
    width: 100%;
    height: 110px;
    object-fit: cover;
    border-radius: 4px;
  }

  .thumb-preview-btn span {
    font-size: 11px;
    color: var(--ink-muted);
  }

  .snapshot-card {
    background: var(--bg-surface);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .snap-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11.5px;
    color: var(--ink);
  }

  .snap-detail {
    margin: 0;
    font-size: 11.5px;
    color: var(--ink-secondary);
    word-break: break-word;
    user-select: text;
  }

  .snap-label {
    font-size: 10.5px;
    font-weight: 700;
    color: var(--ink-muted);
  }

  .snap-json {
    margin: 0;
    padding: 7px;
    border-radius: 5px;
    background: var(--bg-subtle);
    font-size: 11px;
    line-height: 1.45;
    color: var(--ink);
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
    max-height: 180px;
    overflow-y: auto;
  }

  .patch-alert {
    padding: 9px 10px;
    border-radius: var(--radius-sm);
    background: var(--warn-soft);
    border: 1px solid var(--warn-border);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .patch-alert-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-size: 11.5px;
    color: var(--warn-ink);
  }

  .patch-alert-head span {
    font-size: 10px;
    opacity: 0.85;
  }

  .patch-alert-body {
    margin: 0;
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--warn-ink);
    word-break: break-word;
  }

  .patch-reset-btn {
    align-self: flex-start;
    height: 26px;
    padding: 0 10px;
    border-radius: var(--radius-xs);
    background: var(--bg-surface);
    border: 1px solid var(--warn-border);
    color: var(--warn-ink);
    font-size: 11px;
    font-weight: 600;
  }

  .patch-reset-btn:hover {
    background: var(--warn);
    color: #ffffff;
  }

  .loop-scope-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 7px 9px;
    border-radius: var(--radius-xs);
    background: var(--var-soft);
    border: 1px solid var(--var-blue);
    font-size: 11.5px;
    color: var(--var-ink);
  }

  .check-row {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12px;
    color: var(--ink);
    cursor: pointer;
  }

  .field-hint {
    margin: 2px 0 0;
    font-size: 11px;
    line-height: 1.45;
    color: var(--ink-muted);
  }

  .key-badge {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--ink);
  }

  .else-branch-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 7px 9px;
    border-radius: var(--radius-xs);
    background: var(--bg-subtle);
    border: 1px dashed var(--border-strong);
  }
</style>
