<script lang="ts">
  import Icons from "./Icons.svelte";
  import {
    BASE_NODE_WIDTH,
    autoLayoutGraph,
    createNodeFromPreset,
    extractVarOutputsFromNode,
    extractVarRefsFromNode,
    getLoopContainerSize,
    getOutputPorts,
    wouldCreateCycle,
    type NewNodePreset,
  } from "../workflowUtils";
  import type {
    NodeRunState,
    PatchSummary,
    StageGroup,
    WorkflowEdge,
    WorkflowGraph,
    WorkflowNode,
  } from "../types";

  const CARD_W = BASE_NODE_WIDTH;
  const PORT_BASE_Y = 44;
  const PORT_STEP_Y = 24;

  let {
    graph = $bindable(),
    selectedNodeId = $bindable(),
    replaying,
    thumbnails,
    nodeRunStates,
    skillPatches,
    onMarkDirty,
    onToast,
    onExtractSubskill,
    onRecordBranch,
  }: {
    graph: WorkflowGraph;
    selectedNodeId: string | null;
    replaying: boolean;
    thumbnails: Record<string, string>;
    nodeRunStates: Record<string, NodeRunState>;
    skillPatches: Record<string, PatchSummary>;
    onMarkDirty: () => void;
    onToast: (tone: "info" | "ok" | "err", text: string) => void;
    onExtractSubskill?: (nodeIds: string[]) => void;
    onRecordBranch?: (target: {
      edgeId?: string;
      sourceNodeId: string;
      sourceHandle: string;
      targetNodeId?: string;
      targetHandle?: string;
      parentLoopId?: string | null;
    }) => void;
  } = $props();

  let viewportEl: HTMLDivElement | undefined = $state();
  let panX = $state(24);
  let panY = $state(40);
  let zoom = $state(0.95);

  let multiSelectedIds = $state<string[]>([]);
  let hoveredNodeId = $state<string | null>(null);
  let hoveredEdgeId = $state<string | null>(null);
  let addMenuOpen = $state(false);
  let loopMenuTargetId = $state<string | null>(null);
  let edgeInsertTarget = $state<{ edgeId: string; x: number; y: number } | null>(null);
  let copiedNodeId = $state<string | null>(null);

  // Dragging state
  let draggingNode = $state<{
    id: string;
    startClientX: number;
    startClientY: number;
    origX: number;
    origY: number;
    childOrigs: Record<string, { x: number; y: number }>;
    moved: boolean;
  } | null>(null);

  let panning = $state<{
    startClientX: number;
    startClientY: number;
    origPanX: number;
    origPanY: number;
  } | null>(null);

  let connecting = $state<{
    sourceId: string;
    sourceHandle: string;
    startX: number;
    startY: number;
    curX: number;
    curY: number;
  } | null>(null);

  const nodeMap = $derived(new Map(graph.nodes.map((n) => [n.id, n])));

  // Map variable key -> producer node ID for hover dependency highlight
  const varProducers = $derived.by(() => {
    const map = new Map<string, string>();
    for (const n of graph.nodes) {
      for (const outKey of extractVarOutputsFromNode(n)) {
        if (!map.has(outKey)) map.set(outKey, n.id);
      }
    }
    return map;
  });

  const highlightedUpstreamIds = $derived.by(() => {
    const set = new Set<string>();
    const targetId = hoveredNodeId ?? selectedNodeId;
    if (!targetId) return set;
    const node = nodeMap.get(targetId);
    if (!node) return set;
    for (const refKey of extractVarRefsFromNode(node)) {
      const prod = varProducers.get(refKey);
      if (prod && prod !== targetId) set.add(prod);
    }
    return set;
  });

  const visibleNodes = $derived.by(() => {
    const collapsedGroups = new Set(
      graph.groups.filter((g) => g.collapsed).map((g) => g.id),
    );
    return graph.nodes
      .filter((n) => !n.group_id || !collapsedGroups.has(n.group_id))
      .slice()
      .sort((a, b) => {
        const al = a.kind.type === "loop" ? 0 : 1;
        const bl = b.kind.type === "loop" ? 0 : 1;
        return al - bl;
      });
  });

  const visibleNodeSet = $derived(new Set(visibleNodes.map((n) => n.id)));

  const extractableSelectedIds = $derived(
    multiSelectedIds.filter((id) => {
      const n = nodeMap.get(id);
      return (
        n &&
        n.kind.type !== "start" &&
        n.kind.type !== "end" &&
        n.kind.type !== "comment"
      );
    }),
  );

  const groupBoxes = $derived.by(() => {
    return graph.groups.map((grp) => {
      const members = graph.nodes.filter((n) => n.group_id === grp.id);
      if (members.length === 0) {
        return { grp, x: 40, y: 40, w: 260, h: 120, count: 0 };
      }
      const minX = Math.min(...members.map((m) => m.position.x)) - 22;
      const minY = Math.min(...members.map((m) => m.position.y)) - 42;
      const maxX = Math.max(...members.map((m) => m.position.x + CARD_W)) + 22;
      const maxY = Math.max(...members.map((m) => m.position.y + nodeHeight(m))) + 22;
      return {
        grp,
        x: minX,
        y: minY,
        w: grp.collapsed ? 260 : maxX - minX,
        h: grp.collapsed ? 64 : maxY - minY,
        count: members.length,
      };
    });
  });

  function nodeWidth(node: WorkflowNode): number {
    if (node.kind.type === "loop") {
      return getLoopContainerSize(node, graph.nodes).width;
    }
    return CARD_W;
  }

  function nodeHeight(node: WorkflowNode): number {
    if (node.kind.type === "loop") {
      return getLoopContainerSize(node, graph.nodes).height;
    }
    const ports = getOutputPorts(node);
    const portMin = PORT_BASE_Y + Math.max(1, ports.length) * PORT_STEP_Y + 26;
    return Math.max(114, portMin);
  }

  function outputPortPos(node: WorkflowNode, handleId: string): { x: number; y: number } {
    const ports = getOutputPorts(node);
    const idx = Math.max(
      0,
      ports.findIndex((p) => p.id === handleId),
    );
    return {
      x: node.position.x + nodeWidth(node),
      y: node.position.y + PORT_BASE_Y + idx * PORT_STEP_Y,
    };
  }

  function inputPortPos(node: WorkflowNode): { x: number; y: number } {
    return {
      x: node.position.x,
      y: node.position.y + PORT_BASE_Y,
    };
  }

  function bezierPath(x1: number, y1: number, x2: number, y2: number): string {
    const dx = Math.max(54, Math.abs(x2 - x1) * 0.48);
    return `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`;
  }

  function clientToCanvas(clientX: number, clientY: number): { x: number; y: number } {
    if (!viewportEl) return { x: 100, y: 100 };
    const rect = viewportEl.getBoundingClientRect();
    return {
      x: (clientX - rect.left - panX) / zoom,
      y: (clientY - rect.top - panY) / zoom,
    };
  }

  function handleCanvasPointerDown(e: PointerEvent) {
    if (e.button !== 0 && e.button !== 1) return;
    addMenuOpen = false;
    loopMenuTargetId = null;
    edgeInsertTarget = null;
    if (e.button === 0 && !e.shiftKey) {
      selectedNodeId = null;
      multiSelectedIds = [];
    }
    panning = {
      startClientX: e.clientX,
      startClientY: e.clientY,
      origPanX: panX,
      origPanY: panY,
    };
  }

  function handleNodePointerDown(e: PointerEvent, node: WorkflowNode) {
    if (e.button !== 0) return;
    e.stopPropagation();
    addMenuOpen = false;
    loopMenuTargetId = null;
    edgeInsertTarget = null;
    if (e.shiftKey) {
      if (multiSelectedIds.includes(node.id)) {
        multiSelectedIds = multiSelectedIds.filter((id) => id !== node.id);
      } else {
        multiSelectedIds = [...multiSelectedIds, node.id];
      }
    } else {
      multiSelectedIds = [node.id];
    }
    selectedNodeId = node.id;
    const childOrigs: Record<string, { x: number; y: number }> = {};
    if (node.kind.type === "loop") {
      for (const ch of graph.nodes) {
        if (ch.parent_loop_id === node.id) {
          childOrigs[ch.id] = { x: ch.position.x, y: ch.position.y };
        }
      }
    }
    draggingNode = {
      id: node.id,
      startClientX: e.clientX,
      startClientY: e.clientY,
      origX: node.position.x,
      origY: node.position.y,
      childOrigs,
      moved: false,
    };
  }

  function startConnect(e: PointerEvent, sourceId: string, sourceHandle: string) {
    if (e.button !== 0) return;
    e.stopPropagation();
    const node = nodeMap.get(sourceId);
    if (!node) return;
    const p = outputPortPos(node, sourceHandle);
    connecting = {
      sourceId,
      sourceHandle,
      startX: p.x,
      startY: p.y,
      curX: p.x,
      curY: p.y,
    };
  }

  function finishConnectOnNode(e: PointerEvent, targetId: string) {
    if (!connecting) return;
    e.stopPropagation();
    const { sourceId, sourceHandle } = connecting;
    connecting = null;

    if (sourceId === targetId) return;
    const sourceNode = nodeMap.get(sourceId);
    const targetNode = nodeMap.get(targetId);
    if (!sourceNode || !targetNode || targetNode.kind.type === "start") {
      onToast("err", "不能连线回「开始」节点");
      return;
    }
    if (sourceNode.kind.type === "comment" || targetNode.kind.type === "comment") {
      onToast("err", "注释节点仅作画布说明，不参与执行连线");
      return;
    }
    if ((sourceNode.parent_loop_id ?? null) !== (targetNode.parent_loop_id ?? null)) {
      onToast("err", "循环容器内外的节点不能跨边界直接连线");
      return;
    }
    if (wouldCreateCycle(graph, sourceId, targetId)) {
      onToast("err", "禁止形成闭环连线（外层画布保持严格 DAG 无环）");
      return;
    }
    const duplicate = graph.edges.some(
      (ed) =>
        ed.source === sourceId &&
        ed.source_handle === sourceHandle &&
        ed.target === targetId,
    );
    if (duplicate) return;

    // Replace existing edge on the same single-output handle so wiring feels intuitive
    const filteredEdges = graph.edges.filter(
      (ed) => !(ed.source === sourceId && ed.source_handle === sourceHandle),
    );
    const newEdge: WorkflowEdge = {
      id: `e-${sourceId}-${sourceHandle}-${targetId}-${Date.now().toString(36)}`,
      source: sourceId,
      source_handle: sourceHandle,
      target: targetId,
      target_handle: "in",
    };
    graph = { ...graph, edges: [...filteredEdges, newEdge] };
    onMarkDirty();
  }

  function handleWindowPointerMove(e: PointerEvent) {
    if (draggingNode) {
      const dx = (e.clientX - draggingNode.startClientX) / zoom;
      const dy = (e.clientY - draggingNode.startClientY) / zoom;
      if (Math.abs(dx) > 2 || Math.abs(dy) > 2) {
        draggingNode.moved = true;
      }
      const nextX = Math.round(draggingNode.origX + dx);
      const nextY = Math.round(draggingNode.origY + dy);
      const stepDx = nextX - draggingNode.origX;
      const stepDy = nextY - draggingNode.origY;
      graph = {
        ...graph,
        nodes: graph.nodes.map((n) => {
          if (n.id === draggingNode!.id) {
            return { ...n, position: { x: nextX, y: nextY } };
          }
          const origChild = draggingNode!.childOrigs[n.id];
          if (origChild) {
            return {
              ...n,
              position: { x: origChild.x + stepDx, y: origChild.y + stepDy },
            };
          }
          return n;
        }),
      };
    } else if (panning) {
      panX = panning.origPanX + (e.clientX - panning.startClientX);
      panY = panning.origPanY + (e.clientY - panning.startClientY);
    } else if (connecting) {
      const pt = clientToCanvas(e.clientX, e.clientY);
      connecting = { ...connecting, curX: pt.x, curY: pt.y };
    }
  }

  function handleWindowPointerUp() {
    if (draggingNode?.moved) {
      const dragged = nodeMap.get(draggingNode.id);
      if (
        dragged &&
        dragged.kind.type !== "start" &&
        dragged.kind.type !== "end" &&
        dragged.kind.type !== "loop"
      ) {
        const cx = dragged.position.x + CARD_W / 2;
        const cy = dragged.position.y + 45;
        const targetLoop = graph.nodes.find((cand) => {
          if (cand.kind.type !== "loop" || cand.id === dragged.id) return false;
          const sz = getLoopContainerSize(cand, graph.nodes);
          return (
            cx >= cand.position.x &&
            cx <= cand.position.x + sz.width &&
            cy >= cand.position.y + 32 &&
            cy <= cand.position.y + sz.height
          );
        });
        const nextParent = targetLoop?.id ?? null;
        if ((dragged.parent_loop_id ?? null) !== nextParent) {
          const hasInvalidCrossEdge = graph.edges.some((ed) => {
            if (ed.source !== dragged.id && ed.target !== dragged.id) return false;
            const otherId = ed.source === dragged.id ? ed.target : ed.source;
            const other = nodeMap.get(otherId);
            return (other?.parent_loop_id ?? null) !== nextParent;
          });
          if (!hasInvalidCrossEdge) {
            graph = {
              ...graph,
              nodes: graph.nodes.map((n) =>
                n.id === dragged.id ? { ...n, parent_loop_id: nextParent } : n,
              ),
            };
          } else {
            onToast("info", "节点已有跨作用域连线；请先断开连线后再拖入/拖出循环容器");
          }
        }
      }
      onMarkDirty();
    }
    draggingNode = null;
    panning = null;
    connecting = null;
  }

  function handleWheel(e: WheelEvent) {
    if (
      e.target instanceof Element &&
      e.target.closest(".node-palette, .edge-insert-popover, .wf-toolbar, .wf-zoom-bar")
    ) {
      return;
    }
    e.preventDefault();
    if (!viewportEl) return;
    const rect = viewportEl.getBoundingClientRect();
    const mouseX = e.clientX - rect.left;
    const mouseY = e.clientY - rect.top;
    const factor = e.deltaY < 0 ? 1.09 : 0.91;
    const nextZoom = Math.min(1.5, Math.max(0.45, Number((zoom * factor).toFixed(2))));
    const scaleRatio = nextZoom / zoom;
    panX = mouseX - (mouseX - panX) * scaleRatio;
    panY = mouseY - (mouseY - panY) * scaleRatio;
    zoom = nextZoom;
  }

  function handleAutoLayout() {
    graph = autoLayoutGraph(graph);
    onMarkDirty();
    fitView();
  }

  function fitView() {
    if (!viewportEl || visibleNodes.length === 0) return;
    const rect = viewportEl.getBoundingClientRect();
    const minX = Math.min(...visibleNodes.map((n) => n.position.x));
    const minY = Math.min(...visibleNodes.map((n) => n.position.y));
    const maxX = Math.max(...visibleNodes.map((n) => n.position.x + nodeWidth(n)));
    const maxY = Math.max(...visibleNodes.map((n) => n.position.y + nodeHeight(n)));
    const contentW = Math.max(300, maxX - minX + 100);
    const contentH = Math.max(220, maxY - minY + 100);
    const nextZoom = Math.min(
      1.1,
      Math.max(0.45, Math.min((rect.width - 48) / contentW, (rect.height - 48) / contentH)),
    );
    zoom = Number(nextZoom.toFixed(2));
    panX = Math.round((rect.width - contentW * zoom) / 2 - (minX - 50) * zoom);
    panY = Math.round((rect.height - contentH * zoom) / 2 - (minY - 50) * zoom);
  }

  function addNodeAtCenter(preset: NewNodePreset) {
    addMenuOpen = false;
    const rect = viewportEl?.getBoundingClientRect();
    const center = rect
      ? clientToCanvas(rect.left + rect.width / 2, rect.top + rect.height / 2)
      : { x: 340, y: 180 };
    const newNode = createNodeFromPreset(
      preset,
      { x: Math.round(center.x - CARD_W / 2), y: Math.round(center.y - 50) },
      graph.nodes,
    );
    graph = { ...graph, nodes: [...graph.nodes, newNode] };
    selectedNodeId = newNode.id;
    onMarkDirty();
  }

  function addNodeInsideLoop(loopId: string, preset: NewNodePreset) {
    loopMenuTargetId = null;
    if (preset === "loop") {
      onToast("info", "循环容器暂不支持直接嵌套另一层循环，可通过 SubSkill 子技能复用嵌套循环");
      return;
    }
    const loopNode = nodeMap.get(loopId);
    if (!loopNode) return;
    const children = graph.nodes.filter((n) => n.parent_loop_id === loopId);
    const pos =
      children.length === 0
        ? { x: loopNode.position.x + 24, y: loopNode.position.y + 114 }
        : {
            x: Math.max(...children.map((c) => c.position.x)) + 290,
            y: children[children.length - 1].position.y,
          };
    const newNode = createNodeFromPreset(preset, pos, graph.nodes, loopId);
    const nextEdges = [...graph.edges];
    if (children.length > 0) {
      const lastChild = children[children.length - 1];
      const hasOut = nextEdges.some((e) => e.source === lastChild.id);
      if (!hasOut) {
        const primaryOut = lastChild.kind.type === "condition" ? "case_0" : "out";
        nextEdges.push({
          id: `e-loop-${lastChild.id}-${newNode.id}-${Date.now().toString(36)}`,
          source: lastChild.id,
          source_handle: primaryOut,
          target: newNode.id,
          target_handle: "in",
        });
      }
    }
    graph = {
      ...graph,
      nodes: [...graph.nodes, newNode],
      edges: nextEdges,
    };
    selectedNodeId = newNode.id;
    onMarkDirty();
  }

  function insertNodeOnEdge(preset: NewNodePreset) {
    const target = edgeInsertTarget;
    edgeInsertTarget = null;
    if (!target) return;
    const edge = graph.edges.find((e) => e.id === target.edgeId);
    if (!edge) return;
    const srcNode = nodeMap.get(edge.source);
    const parentLoopId = srcNode?.parent_loop_id ?? null;
    if (preset === "loop" && parentLoopId) {
      onToast("info", "循环内部暂不支持直接插入另一层循环");
      return;
    }

    const newNode = createNodeFromPreset(
      preset,
      { x: Math.round(target.x - CARD_W / 2), y: Math.round(target.y - 55) },
      graph.nodes,
      parentLoopId,
    );
    const remainingEdges = graph.edges.filter((e) => e.id !== edge.id);
    const primaryOut = newNode.kind.type === "condition" ? "case_1" : "out";
    const e1: WorkflowEdge = {
      id: `e-${edge.source}-${edge.source_handle}-${newNode.id}-${Date.now().toString(36)}`,
      source: edge.source,
      source_handle: edge.source_handle,
      target: newNode.id,
      target_handle: "in",
    };
    const e2: WorkflowEdge = {
      id: `e-${newNode.id}-${primaryOut}-${edge.target}-${Date.now().toString(36)}`,
      source: newNode.id,
      source_handle: primaryOut,
      target: edge.target,
      target_handle: edge.target_handle,
    };
    const nextGraph = autoLayoutGraph({
      ...graph,
      nodes: [...graph.nodes, newNode],
      edges: [...remainingEdges, e1, e2],
    });
    graph = nextGraph;
    selectedNodeId = newNode.id;
    onMarkDirty();
  }

  function removeNode(nodeId: string) {
    const target = nodeMap.get(nodeId);
    if (!target || target.kind.type === "start" || target.kind.type === "end") return;
    // Auto-bridge simple linear single-in single-out connections on removal
    const incoming = graph.edges.filter((e) => e.target === nodeId);
    const outgoing = graph.edges.filter((e) => e.source === nodeId && e.source_handle !== "on_error");
    let nextEdges = graph.edges.filter((e) => e.source !== nodeId && e.target !== nodeId);
    if (incoming.length === 1 && outgoing.length === 1) {
      nextEdges = [
        ...nextEdges,
        {
          id: `e-bridge-${incoming[0].source}-${outgoing[0].target}-${Date.now().toString(36)}`,
          source: incoming[0].source,
          source_handle: incoming[0].source_handle,
          target: outgoing[0].target,
          target_handle: outgoing[0].target_handle,
        },
      ];
    }
    graph = {
      ...graph,
      nodes: graph.nodes
        .filter((n) => n.id !== nodeId)
        .map((n) => (n.parent_loop_id === nodeId ? { ...n, parent_loop_id: null } : n)),
      edges: nextEdges,
    };
    if (selectedNodeId === nodeId) selectedNodeId = null;
    multiSelectedIds = multiSelectedIds.filter((id) => id !== nodeId);
    onMarkDirty();
  }

  function duplicateNode(sourceId: string) {
    const orig = nodeMap.get(sourceId);
    if (!orig || orig.kind.type === "start" || orig.kind.type === "end") return;
    const existingIds = new Set(graph.nodes.map((n) => n.id));
    const uniqueId = (base: string) => {
      let i = 1;
      let cand = `${base}_copy`;
      while (existingIds.has(cand)) {
        i += 1;
        cand = `${base}_copy_${i}`;
      }
      existingIds.add(cand);
      return cand;
    };

    const cloned = structuredClone(orig) as WorkflowNode;
    cloned.id = uniqueId(orig.id);
    cloned.label = orig.label.endsWith("(副本)") ? orig.label : `${orig.label} (副本)`;
    cloned.position = { x: orig.position.x + 42, y: orig.position.y + 42 };
    if (cloned.kind.type === "ui_action") {
      cloned.kind.step.id = cloned.id;
      cloned.kind.step.intent = cloned.label;
    }

    const extraNodes: WorkflowNode[] = [cloned];
    const extraEdges: WorkflowEdge[] = [];

    if (orig.kind.type === "loop") {
      const idRemap = new Map<string, string>();
      const origChildren = graph.nodes.filter((n) => n.parent_loop_id === orig.id);
      for (const ch of origChildren) {
        const chClone = structuredClone(ch) as WorkflowNode;
        chClone.id = uniqueId(ch.id);
        chClone.parent_loop_id = cloned.id;
        chClone.position = { x: ch.position.x + 42, y: ch.position.y + 42 };
        if (chClone.kind.type === "ui_action") {
          chClone.kind.step.id = chClone.id;
        }
        idRemap.set(ch.id, chClone.id);
        extraNodes.push(chClone);
      }
      for (const e of graph.edges) {
        const s = idRemap.get(e.source);
        const t = idRemap.get(e.target);
        if (s && t) {
          extraEdges.push({
            ...e,
            id: `e-dup-${s}-${t}-${Date.now().toString(36)}`,
            source: s,
            target: t,
          });
        }
      }
    }

    graph = {
      ...graph,
      nodes: [...graph.nodes, ...extraNodes],
      edges: [...graph.edges, ...extraEdges],
    };
    selectedNodeId = cloned.id;
    multiSelectedIds = [cloned.id];
    onMarkDirty();
    onToast("ok", `已复制节点「${orig.label}」`);
  }

  function handleCanvasKeydown(e: KeyboardEvent) {
    const t = e.target as HTMLElement | null;
    if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT")) {
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "d" && selectedNodeId) {
      e.preventDefault();
      duplicateNode(selectedNodeId);
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c" && selectedNodeId) {
      const n = nodeMap.get(selectedNodeId);
      if (n && n.kind.type !== "start" && n.kind.type !== "end") {
        copiedNodeId = selectedNodeId;
      }
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "v" && copiedNodeId) {
      e.preventDefault();
      duplicateNode(copiedNodeId);
    }
  }

  function deleteEdge(edgeId: string) {
    graph = { ...graph, edges: graph.edges.filter((e) => e.id !== edgeId) };
    onMarkDirty();
  }

  function createStageGroup() {
    const ids = multiSelectedIds.filter((id) => {
      const n = nodeMap.get(id);
      return n && n.kind.type !== "start" && n.kind.type !== "end";
    });
    if (ids.length === 0) {
      onToast("info", "按住 Shift 点击选中 1 个或多个步骤节点，即可打包为阶段分组");
      return;
    }
    const grpId = `grp-${Date.now().toString(36)}`;
    const newGrp: StageGroup = {
      id: grpId,
      title: `阶段 ${graph.groups.length + 1}`,
      color: "indigo",
      collapsed: false,
    };
    graph = {
      ...graph,
      groups: [...graph.groups, newGrp],
      nodes: graph.nodes.map((n) => (ids.includes(n.id) ? { ...n, group_id: grpId } : n)),
    };
    onMarkDirty();
  }

  function toggleGroupCollapse(grpId: string) {
    graph = {
      ...graph,
      groups: graph.groups.map((g) => (g.id === grpId ? { ...g, collapsed: !g.collapsed } : g)),
    };
    onMarkDirty();
  }

  function ungroupStage(grpId: string) {
    graph = {
      ...graph,
      groups: graph.groups.filter((g) => g.id !== grpId),
      nodes: graph.nodes.map((n) => (n.group_id === grpId ? { ...n, group_id: null } : n)),
    };
    onMarkDirty();
  }

  function nodeTone(node: WorkflowNode): string {
    switch (node.kind.type) {
      case "start":
        return "start";
      case "end":
        return "end";
      case "extract":
        return "extract";
      case "transform":
        return "transform";
      case "condition":
        return "condition";
      case "loop":
        return "loop";
      case "llm":
        return "llm";
      case "human_gate":
        return "gate";
      case "sub_skill":
        return "subskill";
      case "comment":
        return "comment";
      case "ui_action":
        return node.kind.step.safety.level === "confirm_before" ? "redlight" : "ui";
      default:
        return "ui";
    }
  }

  function nodeIconName(node: WorkflowNode):
    | "flag"
    | "scan-text"
    | "wand"
    | "git-branch"
    | "repeat"
    | "spark"
    | "user-check"
    | "workflow"
    | "sticky-note"
    | "bolt" {
    switch (node.kind.type) {
      case "start":
      case "end":
        return "flag";
      case "extract":
        return "scan-text";
      case "transform":
        return "wand";
      case "condition":
        return "git-branch";
      case "loop":
        return "repeat";
      case "llm":
        return "spark";
      case "human_gate":
        return "user-check";
      case "sub_skill":
        return "workflow";
      case "comment":
        return "sticky-note";
      default:
        return "bolt";
    }
  }

  function nodeKindBadge(node: WorkflowNode): string {
    const k = node.kind;
    switch (k.type) {
      case "start":
        return "开始";
      case "end":
        return "结束";
      case "extract":
        return "读屏/提取";
      case "transform":
        return "变换";
      case "condition":
        return "If / Else";
      case "loop":
        return "循环";
      case "llm":
        return "AI 节点";
      case "human_gate":
        return "人工介入";
      case "sub_skill":
        return "子技能";
      case "comment":
        return "注释";
      case "ui_action": {
        const a = k.step.action;
        if (a.type === "click") return a.button === "right" ? "右键" : "点击";
        if (a.type === "double_click") return "双击";
        if (a.type === "type_text") return "输入";
        if (a.type === "hotkey") return "快捷键";
        if (a.type === "wait") return "等待";
        if (a.type === "extract_value") return "提取";
        return "滚动";
      }
    }
  }

  function nodeSummary(node: WorkflowNode): string {
    const k = node.kind;
    switch (k.type) {
      case "start":
        return k.inputs.length > 0 ? `${k.inputs.length} 个输入参数` : "无入参（直接启动）";
      case "end":
        return k.outputs.length > 0 ? `输出 ${k.outputs.length} 个字段` : "流程结束";
      case "extract":
        return `${k.source === "clipboard" ? "剪贴板" : k.source === "window_title" ? "窗口标题" : k.source === "ocr_region" ? "OCR 识字" : "UIA 控件"} → {{${k.save_as}}}`;
      case "transform":
        return `${k.expr || "(空表达式)"} → {{${k.save_as}}}`;
      case "condition":
        return `${k.branches.length} 路判断 + Else`;
      case "loop": {
        const modeTxt =
          k.loop_mode.mode === "for_each"
            ? `遍历 ${k.loop_mode.list_expr || "列表"}`
            : `重复 ${k.loop_mode.count_expr || "1"} 次`;
        return `${modeTxt}（上限 ${k.max_iterations}）`;
      }
      case "llm":
        return `${k.response_format === "json_schema" ? "JSON 结构化" : "文本推理"}${k.use_vision_screenshot ? " · 识图" : ""}`;
      case "human_gate":
        return k.mode === "input_vars"
          ? `暂停输入 ${k.input_fields.length} 个变量`
          : k.prompt || "等待人工审批确认";
      case "sub_skill":
        return k.skill_id ? `调用 ${k.skill_id}` : "尚未选择目标子技能";
      case "comment":
        return k.note.trim() || "双击或点选后在右侧编辑注释内容";
      case "ui_action": {
        const a = k.step.action;
        if (a.type === "type_text") return a.text || "（空文本）";
        if (a.type === "hotkey")
          return `${a.keys.join(" + ")}${a.allow_desktop ? " · 桌面可用" : ""}`;
        if (a.type === "wait") return `等待 ${a.ms} ms`;
        if (a.type === "extract_value") return `${a.target} → {{${a.save_as}}}`;
        return k.step.locator?.app.process || "桌面控件";
      }
      default:
        return "工作流节点";
    }
  }

  function edgeLabel(edge: WorkflowEdge): { text: string; tone: string } | null {
    if (edge.source_handle === "else") return { text: "ELSE", tone: "else" };
    if (edge.source_handle === "on_error") return { text: "ERR", tone: "err" };
    const src = nodeMap.get(edge.source);
    if (src?.kind.type === "condition") {
      const br = src.kind.branches.find((b) => b.id === edge.source_handle);
      return { text: br?.label || "IF", tone: "branch" };
    }
    return null;
  }

  const presetItems: Array<{ preset: NewNodePreset; label: string; hint: string }> = [
    { preset: "condition", label: "If / Else 条件分支", hint: "变量或窗口/OCR 状态判断" },
    { preset: "loop", label: "Loop 循环容器", hint: "遍历列表或固定次数重复内部节点" },
    { preset: "llm", label: "LLM 大模型推理", hint: "文本推理 / JSON 提取 / 屏幕识图" },
    { preset: "human_gate", label: "人工介入节点", hint: "运行中弹窗确认或补充表单变量" },
    { preset: "sub_skill", label: "SubSkill 子技能", hint: "嵌套复用其他已保存技能" },
    { preset: "extract", label: "读取屏幕 / 剪贴板", hint: "UIA / OCR / 剪贴板存变量" },
    { preset: "transform", label: "变量变换", hint: "模板拼接 / 正则 / JSON / 拆分" },
    { preset: "type_text", label: "输入文本", hint: "支持引用上游变量" },
    { preset: "hotkey", label: "按键组合", hint: "Enter / Ctrl+C 等" },
    { preset: "wait", label: "固定等待", hint: "延时毫秒" },
    { preset: "comment", label: "注释便签 (Comment)", hint: "仅在画布作说明，不参与运行" },
  ];
</script>

<svelte:window
  onpointermove={handleWindowPointerMove}
  onpointerup={handleWindowPointerUp}
  onkeydown={handleCanvasKeydown}
/>

<div
  class="wf-viewport"
  bind:this={viewportEl}
  onpointerdown={handleCanvasPointerDown}
  onwheel={handleWheel}
  role="application"
  aria-label="Workflow 可视化编排画布"
>
  <!-- Top-left floating tools -->
  <div
    class="wf-toolbar"
    role="toolbar"
    aria-label="画布工具栏"
    tabindex="-1"
    onpointerdown={(e) => e.stopPropagation()}
    onwheel={(e) => e.stopPropagation()}
  >
    <div class="tool-wrap">
      <button
        type="button"
        class="wf-tool-btn primary"
        onclick={() => (addMenuOpen = !addMenuOpen)}
        disabled={replaying}
      >
        <Icons name="plus" size={13} />
        <span>添加节点</span>
      </button>
      {#if addMenuOpen}
        <div class="node-palette" onwheel={(e) => e.stopPropagation()}>
          {#each presetItems as item (item.preset)}
            <button
              type="button"
              class="palette-item"
              onclick={() => addNodeAtCenter(item.preset)}
            >
              <strong>{item.label}</strong>
              <span>{item.hint}</span>
            </button>
          {/each}
        </div>
      {/if}
    </div>

    <button
      type="button"
      class="wf-tool-btn"
      onclick={handleAutoLayout}
      title="按拓扑层级自动整理节点位置"
    >
      <Icons name="layout" size={13} />
      <span>自动整理</span>
    </button>

    <button
      type="button"
      class="wf-tool-btn"
      onclick={createStageGroup}
      title="按住 Shift 多选节点后打包为可折叠阶段组"
    >
      <Icons name="layers" size={13} />
      <span>成组{multiSelectedIds.length > 1 ? ` (${multiSelectedIds.length})` : ""}</span>
    </button>

    {#if onExtractSubskill && extractableSelectedIds.length > 0 && !replaying}
      <button
        type="button"
        class="wf-tool-btn accent-outline"
        onclick={() => onExtractSubskill(extractableSelectedIds)}
        title="将当前选中的节点抽离保存为独立可复用子技能，并在本画布替换为 SubSkill 节点"
      >
        <Icons name="workflow" size={13} />
        <span>抽离子技能 ({extractableSelectedIds.length})</span>
      </button>
    {/if}

    {#if selectedNodeId && !replaying}
      {@const sel = nodeMap.get(selectedNodeId)}
      {#if sel && sel.kind.type !== "start" && sel.kind.type !== "end"}
        <button
          type="button"
          class="wf-tool-btn"
          onclick={() => duplicateNode(sel.id)}
          title="复制当前选中节点（快捷键 Ctrl+D 或 Ctrl+C / Ctrl+V）"
        >
          <Icons name="copy" size={13} />
          <span>复制节点</span>
        </button>
      {/if}
    {/if}
  </div>

  <!-- Bottom-right zoom controls -->
  <div
    class="wf-zoom-bar"
    role="toolbar"
    aria-label="画布缩放控制"
    tabindex="-1"
    onpointerdown={(e) => e.stopPropagation()}
  >
    <button
      type="button"
      class="zoom-btn"
      onclick={() => (zoom = Math.max(0.45, Number((zoom - 0.1).toFixed(2))))}
      aria-label="缩小画布"
    >
      −
    </button>
    <span class="zoom-readout mono">{Math.round(zoom * 100)}%</span>
    <button
      type="button"
      class="zoom-btn"
      onclick={() => (zoom = Math.min(1.5, Number((zoom + 0.1).toFixed(2))))}
      aria-label="放大画布"
    >
      +
    </button>
    <button
      type="button"
      class="zoom-btn fit"
      onclick={fitView}
      title="适应画布"
      aria-label="适应画布"
    >
      <Icons name="maximize" size={12} />
    </button>
  </div>

  <!-- Transformed Stage Layer -->
  <div
    class="wf-stage"
    style="transform: translate({panX}px, {panY}px) scale({zoom});"
  >
    <!-- Stage Group Containers -->
    {#each groupBoxes as box (box.grp.id)}
      <div
        class="stage-group"
        class:collapsed={box.grp.collapsed}
        role="group"
        aria-label={box.grp.title}
        style="left: {box.x}px; top: {box.y}px; width: {box.w}px; height: {box.h}px;"
        onpointerdown={(e) => e.stopPropagation()}
      >
        <div class="group-head">
          <button
            type="button"
            class="group-toggle"
            onclick={() => toggleGroupCollapse(box.grp.id)}
          >
            <Icons name={box.grp.collapsed ? "chevron-right" : "chevron-down"} size={12} />
            <span>{box.grp.title}</span>
            <span class="group-count mono">{box.count}</span>
          </button>
          <button
            type="button"
            class="group-ungroup"
            onclick={() => ungroupStage(box.grp.id)}
            title="解散分组"
          >
            <Icons name="x" size={11} />
          </button>
        </div>
      </div>
    {/each}

    <!-- SVG Wires Layer -->
    <svg class="wf-edges" width="6000" height="4000">
      {#each graph.edges as edge (edge.id)}
        {@const src = nodeMap.get(edge.source)}
        {@const dst = nodeMap.get(edge.target)}
        {#if src && dst && visibleNodeSet.has(src.id) && visibleNodeSet.has(dst.id)}
          {@const p1 = outputPortPos(src, edge.source_handle)}
          {@const p2 = inputPortPos(dst)}
          {@const d = bezierPath(p1.x, p1.y, p2.x, p2.y)}
          {@const isActive =
            nodeRunStates[src.id]?.status === "running" ||
            nodeRunStates[dst.id]?.status === "running"}
          {@const isSelectedEdge =
            hoveredEdgeId === edge.id ||
            selectedNodeId === src.id ||
            selectedNodeId === dst.id}
          <g
            class="edge-group"
            role="presentation"
            onmouseenter={() => (hoveredEdgeId = edge.id)}
            onmouseleave={() => {
              if (hoveredEdgeId === edge.id) hoveredEdgeId = null;
            }}
          >
            <path {d} class="edge-hit" />
            <path
              {d}
              class="edge-line"
              class:active={isActive}
              class:selected={isSelectedEdge}
              class:err={edge.source_handle === "on_error"}
              class:else-edge={edge.source_handle === "else"}
            />
          </g>
        {/if}
      {/each}

      {#if connecting}
        <path
          d={bezierPath(connecting.startX, connecting.startY, connecting.curX, connecting.curY)}
          class="edge-preview"
        />
      {/if}
    </svg>

    <!-- Edge Midpoint Badges & Insert-on-Edge Controls -->
    {#each graph.edges as edge (edge.id)}
      {@const src = nodeMap.get(edge.source)}
      {@const dst = nodeMap.get(edge.target)}
      {#if src && dst && visibleNodeSet.has(src.id) && visibleNodeSet.has(dst.id)}
        {@const p1 = outputPortPos(src, edge.source_handle)}
        {@const p2 = inputPortPos(dst)}
        {@const mx = (p1.x + p2.x) / 2}
        {@const my = (p1.y + p2.y) / 2}
        {@const lbl = edgeLabel(edge)}
        <div
          class="edge-mid"
          class:revealed={hoveredEdgeId === edge.id || edgeInsertTarget?.edgeId === edge.id}
          role="group"
          aria-label="连线操作"
          style="left: {mx}px; top: {my}px;"
          onpointerdown={(e) => e.stopPropagation()}
          onmouseenter={() => (hoveredEdgeId = edge.id)}
          onmouseleave={() => {
            if (hoveredEdgeId === edge.id) hoveredEdgeId = null;
          }}
        >
          {#if lbl}
            <span class="edge-tag {lbl.tone}">{lbl.text}</span>
          {/if}
          {#if !replaying}
            <button
              type="button"
              class="edge-action-btn"
              title="在此连线中间插入节点"
              onclick={() =>
                (edgeInsertTarget =
                  edgeInsertTarget?.edgeId === edge.id ? null : { edgeId: edge.id, x: mx, y: my })}
            >
              +
            </button>
            <button
              type="button"
              class="edge-action-btn del"
              title="删除连线"
              onclick={() => deleteEdge(edge.id)}
            >
              ×
            </button>
          {/if}
        </div>
      {/if}
    {/each}

    <!-- Inline Insert-on-Edge Menu -->
    {#if edgeInsertTarget}
      <div
        class="edge-insert-popover"
        role="menu"
        tabindex="-1"
        style="left: {edgeInsertTarget.x}px; top: {edgeInsertTarget.y + 18}px;"
        onpointerdown={(e) => e.stopPropagation()}
        onwheel={(e) => e.stopPropagation()}
      >
        <div class="pop-title">在此处插入节点</div>
        {#if onRecordBranch}
          {@const edge = graph.edges.find((e) => e.id === edgeInsertTarget?.edgeId)}
          {#if edge}
            {@const srcNode = nodeMap.get(edge.source)}
            <button
              type="button"
              class="palette-item rec-branch-item"
              onclick={() => {
                edgeInsertTarget = null;
                onRecordBranch({
                  edgeId: edge.id,
                  sourceNodeId: edge.source,
                  sourceHandle: edge.source_handle,
                  targetNodeId: edge.target,
                  targetHandle: edge.target_handle,
                  parentLoopId: srcNode?.parent_loop_id ?? null,
                });
              }}
            >
              <strong>
                <span class="inline-rec-dot"></span>
                在此连线局部录演步骤
              </strong>
              <span>开启胶囊录制操作一遍，停录后自动接回此处</span>
            </button>
          {/if}
        {/if}
        {#each presetItems.filter((p) => p.preset !== "comment") as item (item.preset)}
          <button
            type="button"
            class="palette-item"
            onclick={() => insertNodeOnEdge(item.preset)}
          >
            <strong>{item.label}</strong>
            <span>{item.hint}</span>
          </button>
        {/each}
      </div>
    {/if}

    {#if loopMenuTargetId}
      {@const targetLoop = nodeMap.get(loopMenuTargetId)}
      {#if targetLoop}
        <div
          class="edge-insert-popover loop-insert-popover"
          role="menu"
          tabindex="-1"
          style="left: {targetLoop.position.x + nodeWidth(targetLoop) - 12}px; top: {targetLoop.position.y + 70}px;"
          onpointerdown={(e) => e.stopPropagation()}
          onwheel={(e) => e.stopPropagation()}
        >
          <div class="pop-title">往循环内添加节点</div>
          {#each presetItems.filter((p) => p.preset !== "loop") as item (item.preset)}
            <button
              type="button"
              class="palette-item"
              onclick={() => addNodeInsideLoop(targetLoop.id, item.preset)}
            >
              <strong>{item.label}</strong>
              <span>{item.hint}</span>
            </button>
          {/each}
        </div>
      {/if}
    {/if}

    <!-- Node Cards -->
    {#each visibleNodes as node (node.id)}
      {@const tone = nodeTone(node)}
      {@const ports = getOutputPorts(node)}
      {@const runState = nodeRunStates[node.id]}
      {@const isSelected = selectedNodeId === node.id || multiSelectedIds.includes(node.id)}
      {@const isDepHighlight = highlightedUpstreamIds.has(node.id)}
      {@const varOuts = extractVarOutputsFromNode(node)}
      {@const varIns = extractVarRefsFromNode(node)}
      {@const thumb = node.kind.type === "ui_action" ? thumbnails[node.kind.step.id] : undefined}
      {@const patch = node.kind.type === "ui_action" ? skillPatches[node.kind.step.id] : undefined}
      <div
        class="wf-node tone-{tone}"
        class:is-loop={node.kind.type === "loop"}
        class:in-loop={Boolean(node.parent_loop_id)}
        class:selected={isSelected}
        class:dep-highlight={isDepHighlight}
        class:running={runState?.status === "running"}
        class:success={runState?.status === "success"}
        class:failed={runState?.status === "failed"}
        class:skipped={runState?.status === "skipped"}
        style="left: {node.position.x}px; top: {node.position.y}px; width: {nodeWidth(node)}px; min-height: {nodeHeight(node)}px;"
        onpointerdown={(e) => handleNodePointerDown(e, node)}
        onpointerup={(e) => finishConnectOnNode(e, node.id)}
        onmouseenter={() => (hoveredNodeId = node.id)}
        onmouseleave={() => {
          if (hoveredNodeId === node.id) hoveredNodeId = null;
        }}
        role="button"
        tabindex="0"
        onkeydown={(e) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            selectedNodeId = node.id;
          } else if ((e.key === "Delete" || e.key === "Backspace") && selectedNodeId === node.id) {
            removeNode(node.id);
          }
        }}
      >
        <!-- Input Port -->
        {#if node.kind.type !== "start" && node.kind.type !== "comment"}
          <div
            class="port in-port"
            role="presentation"
            style="top: {PORT_BASE_Y - 6}px;"
            onpointerup={(e) => finishConnectOnNode(e, node.id)}
            title="接入端口"
          ></div>
        {/if}

        <!-- Output Ports -->
        {#each ports as port, pIdx (port.id)}
          <button
            type="button"
            class="port out-port {port.tone}"
            style="top: {PORT_BASE_Y + pIdx * PORT_STEP_Y - 6}px;"
            onpointerdown={(e) => startConnect(e, node.id, port.id)}
            title={port.label ? `从「${port.label}」拖拽连线` : "拖拽连线至下一节点"}
            aria-label={port.label || "输出端口"}
          >
            {#if port.label}
              <span class="port-caption">{port.label}</span>
            {/if}
          </button>
        {/each}

        <!-- Header -->
        <div class="node-head">
          <span class="node-icon">
            <Icons name={nodeIconName(node)} size={12} />
          </span>
          <span class="node-title" title={node.label}>{node.label}</span>
          <span class="node-kind-pill">{nodeKindBadge(node)}</span>
          {#if node.kind.type !== "start" && node.kind.type !== "end" && !replaying}
            <button
              type="button"
              class="node-del"
              title="删除节点"
              aria-label="删除节点"
              onpointerdown={(e) => e.stopPropagation()}
              onclick={(e) => {
                e.stopPropagation();
                removeNode(node.id);
              }}
            >
              <Icons name="x" size={11} />
            </button>
          {/if}
        </div>

        <!-- Body -->
        <div class="node-body" style="padding-right: {ports.some((p) => p.label) ? 56 : 12}px;">
          {#if node.kind.type === "loop"}
            <div class="loop-bar">
              <span class="node-summary">{nodeSummary(node)}</span>
              {#if !replaying}
                <div class="loop-add-wrap" role="presentation" onpointerdown={(e) => e.stopPropagation()}>
                  <button
                    type="button"
                    class="loop-add-btn"
                    onclick={() =>
                      (loopMenuTargetId = loopMenuTargetId === node.id ? null : node.id)}
                  >
                    <Icons name="plus" size={11} />
                    <span>内部节点</span>
                  </button>
                </div>
              {/if}
            </div>
            {#if getLoopContainerSize(node, graph.nodes).children.length === 0}
              <div class="loop-empty-drop">
                将外部节点拖入此框，或点击右上角「+ 内部节点」编排循环体
              </div>
            {/if}
          {:else if node.kind.type === "comment"}
            <p class="comment-note">{nodeSummary(node)}</p>
          {:else if thumb}
            <div class="node-thumb-row">
              <img src={thumb} alt={node.label} class="node-thumb" />
              <p class="node-summary">{nodeSummary(node)}</p>
            </div>
          {:else}
            <p class="node-summary">{nodeSummary(node)}</p>
          {/if}

          {#if varIns.length > 0 || varOuts.length > 0 || patch}
            <div class="io-chips">
              {#if patch}
                <span
                  class="io-chip patch mono"
                  title={`已存在本地示教补丁：${patch.reason}（点击节点可在右侧清除）`}
                >
                  {`补丁 → ${patch.new_process || "已重定向"}`}
                </span>
              {/if}
              {#each varIns as vk (vk)}
                <span class="io-chip in mono" title="引用变量">{`← {{${vk}}}`}</span>
              {/each}
              {#each varOuts as vk (vk)}
                <span class="io-chip out mono" title="产出变量">{`→ {{${vk}}}`}</span>
              {/each}
            </div>
          {/if}
        </div>

        <!-- Run State Footer -->
        {#if runState && runState.status !== "idle"}
          <div class="node-run-foot mono {runState.status}" title={runState.detail}>
            <span class="run-dot"></span>
            <span class="run-tier">{runState.tier || runState.status}</span>
            <span class="run-ms">{runState.latency_ms} ms</span>
          </div>
          {#if runState.status === "failed" && runState.detail}
            <div class="node-err-msg" title={runState.detail}>{runState.detail}</div>
          {/if}
        {/if}
      </div>
    {/each}
  </div>
</div>

<style>
  .wf-viewport {
    position: relative;
    flex: 1;
    min-height: 460px;
    height: 100%;
    overflow: hidden;
    background-color: var(--bg-canvas);
    background-image: radial-gradient(var(--border-strong) 1px, transparent 1px);
    background-size: 20px 20px;
    cursor: grab;
    user-select: none;
  }

  .wf-viewport:active {
    cursor: grabbing;
  }

  .wf-toolbar {
    position: absolute;
    top: 14px;
    left: 16px;
    z-index: 20;
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .tool-wrap {
    position: relative;
  }

  .wf-tool-btn {
    height: 30px;
    padding: 0 11px;
    border-radius: var(--radius-xs);
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    color: var(--ink-secondary);
    font-size: 12px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    box-shadow: var(--shadow-xs);
  }

  .wf-tool-btn:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .wf-tool-btn.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-solid);
  }

  .wf-tool-btn.primary:hover {
    background: var(--accent-hover);
    color: var(--on-solid);
  }

  .node-palette,
  .edge-insert-popover {
    position: absolute;
    top: 36px;
    left: 0;
    width: 228px;
    max-height: min(440px, 65vh);
    overflow-y: auto;
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
    box-shadow: var(--shadow-float);
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 3px;
    z-index: 40;
  }

  .edge-insert-popover {
    transform: translateX(-50%);
  }

  .edge-insert-popover.loop-insert-popover {
    transform: translateX(-100%);
  }

  .pop-title {
    padding: 4px 8px;
    font-size: 11px;
    font-weight: 700;
    color: var(--ink-muted);
  }

  .palette-item {
    text-align: left;
    padding: 7px 9px;
    border-radius: var(--radius-xs);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .palette-item:hover {
    background: var(--bg-hover);
  }

  .palette-item strong {
    font-size: 12px;
    color: var(--ink);
  }

  .palette-item span {
    font-size: 11px;
    color: var(--ink-muted);
  }

  .palette-item.rec-branch-item {
    background: var(--rec-soft);
    border: 1px solid color-mix(in srgb, var(--rec) 32%, transparent);
    margin-bottom: 3px;
  }

  .palette-item.rec-branch-item strong {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--rec-ink);
  }

  .inline-rec-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--rec);
    flex-shrink: 0;
  }

  .wf-zoom-bar {
    position: absolute;
    right: 16px;
    bottom: 16px;
    z-index: 20;
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 3px;
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow-sm);
  }

  .zoom-btn {
    width: 26px;
    height: 24px;
    border-radius: 5px;
    color: var(--ink-secondary);
    font-size: 14px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .zoom-btn:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .zoom-readout {
    min-width: 44px;
    text-align: center;
    font-size: 11px;
    color: var(--ink-secondary);
  }

  .wf-stage {
    position: absolute;
    top: 0;
    left: 0;
    transform-origin: 0 0;
  }

  .stage-group {
    position: absolute;
    border-radius: var(--radius-lg);
    border: 1.5px dashed var(--accent-border);
    background: color-mix(in srgb, var(--accent-soft) 55%, transparent);
    pointer-events: auto;
  }

  .stage-group.collapsed {
    background: var(--bg-surface);
    border-style: solid;
  }

  .group-head {
    padding: 8px 10px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .group-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    font-weight: 700;
    color: var(--accent-ink);
  }

  .group-count {
    font-size: 10.5px;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--bg-surface);
    color: var(--ink-muted);
  }

  .group-ungroup {
    width: 20px;
    height: 20px;
    border-radius: 5px;
    color: var(--ink-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .group-ungroup:hover {
    background: var(--bg-hover);
    color: var(--danger);
  }

  .wf-edges {
    position: absolute;
    top: 0;
    left: 0;
    overflow: visible;
    pointer-events: none;
  }

  .edge-hit {
    fill: none;
    stroke: transparent;
    stroke-width: 16px;
    pointer-events: stroke;
    cursor: pointer;
  }

  .edge-line {
    fill: none;
    stroke: var(--border-strong);
    stroke-width: 2px;
    transition: stroke 140ms, stroke-width 140ms;
  }

  .edge-line.selected {
    stroke: var(--accent);
    stroke-width: 2.5px;
  }

  .edge-line.else-edge {
    stroke-dasharray: 5 4;
  }

  .edge-line.err {
    stroke: var(--danger);
    stroke-dasharray: 4 3;
  }

  .edge-line.active {
    stroke: var(--accent);
    stroke-width: 2.8px;
    stroke-dasharray: 8 5;
    animation: edgeFlow 0.7s linear infinite;
  }

  @keyframes edgeFlow {
    to {
      stroke-dashoffset: -26;
    }
  }

  .edge-preview {
    fill: none;
    stroke: var(--accent);
    stroke-width: 2.2px;
    stroke-dasharray: 5 4;
  }

  .edge-mid {
    position: absolute;
    transform: translate(-50%, -50%);
    display: inline-flex;
    align-items: center;
    gap: 3px;
    z-index: 8;
  }

  .edge-tag {
    font-size: 10px;
    font-weight: 700;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    color: var(--ink-secondary);
  }

  .edge-tag.branch {
    background: var(--warn-soft);
    border-color: var(--warn-border);
    color: var(--warn-ink);
  }

  .edge-tag.err {
    background: var(--danger-soft);
    border-color: var(--danger-border);
    color: var(--danger-ink);
  }

  .edge-action-btn {
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    color: var(--ink-secondary);
    font-size: 12px;
    line-height: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    opacity: 0;
    transition: opacity 120ms, transform 120ms;
    box-shadow: var(--shadow-xs);
  }

  .edge-mid.revealed .edge-action-btn,
  .edge-mid:hover .edge-action-btn {
    opacity: 1;
  }

  .edge-action-btn:hover {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-solid);
    transform: scale(1.1);
  }

  .edge-action-btn.del:hover {
    background: var(--danger);
    border-color: var(--danger);
  }

  .wf-node {
    position: absolute;
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    box-shadow: var(--shadow-sm);
    cursor: pointer;
    display: flex;
    flex-direction: column;
    transition: border-color 140ms, box-shadow 140ms, opacity 140ms;
    z-index: 5;
  }

  .wf-node:hover {
    border-color: var(--accent);
  }

  .wf-node.selected {
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--ring), var(--shadow-sm);
    z-index: 10;
  }

  .wf-node.dep-highlight {
    border-color: var(--var-blue);
    box-shadow: 0 0 0 2px var(--var-soft), var(--shadow-sm);
  }

  .wf-node.running {
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--ring), var(--shadow-sm);
  }

  .wf-node.success {
    border-color: var(--safe);
  }

  .wf-node.failed {
    border-color: var(--danger);
  }

  .wf-node.skipped {
    opacity: 0.52;
  }

  .node-head {
    height: 32px;
    padding: 0 8px 0 10px;
    border-bottom: 1px solid var(--border-subtle);
    border-radius: var(--radius) var(--radius) 0 0;
    display: flex;
    align-items: center;
    gap: 6px;
    background: var(--bg-subtle);
  }

  .wf-node.tone-start .node-head {
    background: var(--safe-soft);
    color: var(--safe-ink);
  }

  .wf-node.tone-extract .node-head {
    background: var(--var-soft);
    color: var(--var-ink);
  }

  .wf-node.tone-transform .node-head {
    background: var(--macro-soft);
    color: var(--macro);
  }

  .wf-node.tone-condition .node-head {
    background: var(--warn-soft);
    color: var(--warn-ink);
  }

  .wf-node.tone-redlight .node-head {
    background: var(--rec-soft);
    color: var(--rec-ink);
  }

  .wf-node.tone-loop .node-head {
    background: var(--var-soft);
    color: var(--var-ink);
  }

  .wf-node.tone-llm .node-head {
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .wf-node.tone-gate .node-head {
    background: var(--warn-soft);
    color: var(--warn-ink);
  }

  .wf-node.tone-subskill .node-head {
    background: var(--macro-soft);
    color: var(--macro);
  }

  .wf-node.tone-comment {
    background: color-mix(in srgb, var(--warn-soft) 72%, var(--bg-surface));
    border-style: dashed;
    border-color: var(--warn-border);
  }

  .wf-node.tone-comment .node-head {
    background: var(--warn-soft);
    color: var(--warn-ink);
  }

  .comment-note {
    margin: 0;
    font-size: 12px;
    line-height: 1.55;
    color: var(--ink-secondary);
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
  }

  .wf-node.is-loop {
    z-index: 2;
    background: color-mix(in srgb, var(--bg-subtle) 82%, transparent);
    border-style: dashed;
    border-width: 1.5px;
    border-color: var(--var-blue);
  }

  .wf-node.is-loop.selected {
    z-index: 3;
  }

  .wf-node.in-loop {
    z-index: 7;
  }

  .loop-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .loop-add-wrap {
    position: relative;
    flex-shrink: 0;
  }

  .loop-add-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 8px;
    border-radius: 5px;
    font-size: 11px;
    font-weight: 600;
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    color: var(--ink);
  }

  .loop-add-btn:hover {
    border-color: var(--accent);
    color: var(--accent);
  }

  .loop-empty-drop {
    margin-top: 8px;
    padding: 26px 14px;
    border-radius: var(--radius-sm);
    border: 1px dashed var(--border-strong);
    text-align: center;
    font-size: 11.5px;
    color: var(--ink-muted);
    background: var(--bg-surface);
  }

  .wf-tool-btn.accent-outline {
    border-color: var(--accent);
    color: var(--accent);
    background: var(--accent-soft);
  }

  .node-icon {
    display: inline-flex;
    flex-shrink: 0;
  }

  .node-title {
    flex: 1;
    min-width: 0;
    font-size: 12px;
    font-weight: 700;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .node-kind-pill {
    font-size: 10px;
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 5px;
    background: var(--bg-surface);
    color: var(--ink-muted);
    border: 1px solid var(--border);
    flex-shrink: 0;
  }

  .node-del {
    width: 18px;
    height: 18px;
    border-radius: 4px;
    color: var(--ink-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .node-del:hover {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .node-body {
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    flex: 1;
  }

  .node-thumb-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .node-thumb {
    width: 44px;
    height: 30px;
    object-fit: cover;
    border-radius: 4px;
    border: 1px solid var(--border);
    flex-shrink: 0;
  }

  .node-summary {
    margin: 0;
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--ink-secondary);
    word-break: break-word;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .io-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .io-chip {
    font-size: 10px;
    padding: 1px 6px;
    border-radius: 4px;
  }

  .io-chip.in {
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .io-chip.out {
    background: var(--var-soft);
    color: var(--var-ink);
  }

  .io-chip.patch {
    background: var(--warn-soft);
    color: var(--warn-ink);
    border: 1px solid var(--warn-border);
  }

  .node-err-msg {
    padding: 4px 10px 7px;
    font-size: 11px;
    line-height: 1.4;
    color: var(--danger-ink);
    background: var(--danger-soft);
    border-top: 1px solid var(--danger-border);
    border-radius: 0 0 var(--radius) var(--radius);
    word-break: break-word;
    user-select: text;
  }

  .node-run-foot {
    padding: 4px 10px;
    border-top: 1px solid var(--border-subtle);
    font-size: 10.5px;
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--ink-muted);
  }

  .node-run-foot.success {
    color: var(--safe-ink);
  }

  .node-run-foot.failed {
    color: var(--danger);
  }

  .run-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: currentColor;
  }

  .run-tier {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .port {
    position: absolute;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--bg-surface);
    border: 2px solid var(--accent);
    z-index: 12;
  }

  .port.in-port {
    left: -7px;
  }

  .port.out-port {
    right: -7px;
    cursor: crosshair;
  }

  .port.out-port:hover {
    transform: scale(1.25);
    background: var(--accent);
  }

  .port.out-port.branch {
    border-color: var(--warn);
  }

  .port.out-port.else {
    border-color: var(--ink-muted);
  }

  .port.out-port.error {
    border-color: var(--danger);
  }

  .port-caption {
    position: absolute;
    right: 16px;
    top: 50%;
    transform: translateY(-50%);
    font-size: 10px;
    font-weight: 600;
    color: var(--ink-muted);
    white-space: nowrap;
    max-width: 52px;
    overflow: hidden;
    text-overflow: ellipsis;
    pointer-events: none;
  }
</style>
