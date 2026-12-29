import { createFileIcon } from "../core/fileIcons";
import { $, api, el, logEvent, state } from "../core/state";
import { openEditorFile } from "../editor/tabs";

const LANE_COLORS = ["#c586c0", "#89d185", "#4fc1ff", "#e2c08d", "#f48771", "#a3e635"];
const ROW_H = 22;
const LANE_W = 14;
const MID_Y = ROW_H / 2;

let allRepos: any[] = [];
let selectedTimelineRepoRoot = "";
let branchDialogRepoRoot = "";
let diffState: { repoRoot: string; file: string; staged: boolean; isStaged: boolean } | null = null;
let changesRatio = 0.55;

// Always keyed by full repo.root so duplicate submodule names (e.g. two IFR_LIB) stay isolated.
const repoOpenState = new Map<string, boolean>();
const groupOpenState = new Map<string, boolean>();
const commitDrafts = new Map<string, string>();

function gitTargetPath(): string | undefined {
  return state.project?.base_dir || state.project?.project_path || undefined;
}

function setStatus(text: string): void {
  const elStatus = $("gitOpStatus");
  if (elStatus) elStatus.textContent = text;
}

function splitFileParts(relPath: string): { name: string; dir: string } {
  const norm = relPath.replace(/\\/g, "/");
  const idx = norm.lastIndexOf("/");
  if (idx < 0) return { name: norm, dir: "" };
  return { name: norm.slice(idx + 1), dir: norm.slice(0, idx) };
}

function statusClass(status: string): string {
  const c = (status || "").trim().charAt(0).toUpperCase();
  if (c === "?" || c === "U") return "git-badge st-u";
  if (c === "A") return "git-badge st-a";
  if (c === "M") return "git-badge st-m";
  if (c === "D") return "git-badge st-d";
  if (c === "R") return "git-badge st-r";
  return "git-badge";
}

function stopSummaryToggle(node: HTMLElement): void {
  node.addEventListener("click", (e) => e.stopPropagation());
  node.addEventListener("keydown", (e) => {
    if (e.key === " " || e.key === "Enter") e.stopPropagation();
  });
}

function syncPaneSplitLayout(): void {
  const changesPane = $("gitChangesPane") as HTMLElement | null;
  const timelinePane = $("gitTimelinePane") as HTMLElement | null;
  const splitter = $("gitPaneSplitter") as HTMLElement | null;
  const changesBtn = $("gitChangesToggle") as HTMLButtonElement | null;
  const timelineBtn = $("gitTimelineToggle") as HTMLButtonElement | null;
  if (!changesPane || !timelinePane) return;

  const cOpen = changesPane.dataset.open !== "false";
  const tOpen = timelinePane.dataset.open !== "false";

  if (changesBtn) {
    changesBtn.setAttribute("aria-expanded", String(cOpen));
    const chev = changesBtn.querySelector(".git-chevron");
    if (chev) chev.textContent = cOpen ? "▾" : "▸";
  }
  if (timelineBtn) {
    timelineBtn.setAttribute("aria-expanded", String(tOpen));
    const chev = timelineBtn.querySelector(".git-chevron");
    if (chev) chev.textContent = tOpen ? "▾" : "▸";
  }

  if (cOpen && tOpen) {
    if (splitter) splitter.hidden = false;
    changesPane.style.flex = `${changesRatio} 1 0`;
    timelinePane.style.flex = `${(1 - changesRatio).toFixed(4)} 1 0`;
  } else {
    if (splitter) splitter.hidden = true;
    changesPane.style.flex = "";
    timelinePane.style.flex = "";
  }
}

function renderFileRow(repoRoot: string, e: any, isStaged: boolean): HTMLElement {
  const { name, dir } = splitFileParts(e.path);
  const badgeText = e.untracked ? "U" : (e.status || (isStaged ? "S" : "M"));
  const row = el("div", { class: "git-file-row" });

  row.appendChild(el("button", {
    type: "button",
    class: "git-file-btn",
    title: `${e.resolved_path} (点击查看 Diff)`,
    onclick: () => openGitDiff(repoRoot, e.path, isStaged),
  }, [
    createFileIcon(name),
    el("span", { class: "git-file-name", text: name }),
    dir ? el("span", { class: "git-file-dir", text: dir }) : null,
  ]));

  const actWrap = el("span", { class: "git-file-actions" });
  if (isStaged) {
    actWrap.appendChild(el("button", {
      type: "button",
      class: "btn btn-xs",
      text: "-",
      title: "取消暂存 (Unstage)",
      onclick: () => unstageFiles(repoRoot, [e.path], false),
    }));
  } else {
    actWrap.appendChild(el("button", {
      type: "button",
      class: "btn btn-xs",
      text: "↶",
      title: "放弃更改 (Discard)",
      onclick: () => discardFile(repoRoot, e.path, Boolean(e.untracked)),
    }));
    actWrap.appendChild(el("button", {
      type: "button",
      class: "btn btn-xs",
      text: "+",
      title: "暂存 (Stage)",
      onclick: () => stageFiles(repoRoot, [e.path], false),
    }));
  }
  actWrap.appendChild(el("button", {
    type: "button",
    class: "btn btn-xs",
    text: "↗",
    title: "打开文件",
    onclick: () => openEditorFile(e.resolved_path, 1, null, true),
  }));
  row.appendChild(actWrap);
  row.appendChild(el("span", { class: statusClass(badgeText), text: badgeText }));
  return row;
}

function renderRepoNode(repo: any, isPrimary: boolean): HTMLElement {
  const root: string = repo.root;
  const entries: any[] = repo.entries || [];
  const staged = entries.filter((e) => e.staged);
  const unstaged = entries.filter((e) => e.unstaged || e.untracked);

  const det = el("details", {
    class: isPrimary ? "git-repo-node is-root" : "git-repo-node is-submodule",
  }) as HTMLDetailsElement;
  const savedOpen = repoOpenState.get(root);
  det.open = savedOpen !== undefined ? savedOpen : (isPrimary || entries.length > 0);
  det.addEventListener("toggle", () => repoOpenState.set(root, det.open));

  // Summary row (Level 2 for main project, Level 3 for submodule/nested repo)
  const summary = el("summary", { class: "git-repo-summary" });
  summary.appendChild(el("span", {
    class: "git-repo-icon",
    text: isPrimary ? "◫" : "⊟",
    "aria-hidden": "true",
  }));
  summary.appendChild(el("span", {
    class: "git-repo-name",
    text: repo.name || root.split(/[\\/]/).pop() || "repo",
    title: root,
  }));
  if (repo.rel_path) {
    summary.appendChild(el("span", {
      class: "git-repo-rel mono",
      text: repo.rel_path,
      title: repo.rel_path,
    }));
  }

  const actions = el("span", { class: "git-repo-actions" });
  const brSel = el("select", {
    class: "git-branch-select",
    "aria-label": `切换 ${repo.name} 分支`,
    title: `分支: ${repo.branch || "HEAD"}`,
  }) as HTMLSelectElement;
  stopSummaryToggle(brSel);
  for (const b of repo.branches || []) {
    const opt = el("option", { value: b.name, text: b.name }) as HTMLOptionElement;
    if (b.current) opt.selected = true;
    brSel.appendChild(opt);
  }
  brSel.addEventListener("change", () => {
    if (brSel.value) switchBranch(root, brSel.value, false);
  });
  actions.appendChild(brSel);

  if (repo.ahead > 0 || repo.behind > 0) {
    actions.appendChild(el("span", {
      class: "git-sync-pill mono",
      text: `↑${repo.ahead}↓${repo.behind}`,
      title: `领先 ${repo.ahead} / 落后 ${repo.behind}`,
    }));
  }

  const newBrBtn = el("button", {
    type: "button",
    class: "btn btn-xs",
    text: "+",
    title: `在 ${repo.name} 新建分支`,
    onclick: () => openCreateBranchDialog(root),
  });
  stopSummaryToggle(newBrBtn);
  actions.appendChild(newBrBtn);

  actions.appendChild(el("span", {
    class: "git-count-pill",
    text: String(entries.length),
    title: `共 ${entries.length} 项更改`,
  }));

  summary.appendChild(actions);
  det.appendChild(summary);

  // Body
  const body = el("div", { class: "git-repo-body" });
  const msgArea = el("textarea", {
    rows: "2",
    placeholder: `消息 (Ctrl+Enter 在 “${repo.branch || "HEAD"}” 提交)`,
    "aria-label": `${repo.name} 提交说明`,
  }) as HTMLTextAreaElement;
  msgArea.value = commitDrafts.get(root) || "";
  msgArea.addEventListener("input", () => commitDrafts.set(root, msgArea.value));
  msgArea.addEventListener("keydown", (e: KeyboardEvent) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      e.preventDefault();
      commitChanges(root, msgArea);
    }
  });
  body.appendChild(msgArea);

  body.appendChild(el("div", { class: "git-commit-bar" }, [
    el("button", {
      type: "button",
      class: "btn btn-primary btn-xs",
      text: "✓ 提交",
      onclick: () => commitChanges(root, msgArea),
    }),
  ]));

  // Collapsible Staged group
  if (staged.length) {
    const sKey = `${root}::staged`;
    const gDet = el("details", { class: "git-group" }) as HTMLDetailsElement;
    gDet.open = groupOpenState.get(sKey) ?? true;
    gDet.addEventListener("toggle", () => groupOpenState.set(sKey, gDet.open));

    const gSummary = el("summary", { class: "git-group-summary" }, [
      el("span", { text: "已暂存的更改" }),
    ]);
    const gAct = el("span", { class: "git-group-actions" });
    const unstageAllBtn = el("button", {
      type: "button",
      class: "btn btn-xs",
      text: "-",
      title: "取消全部暂存",
      onclick: () => unstageFiles(root, [], true),
    });
    stopSummaryToggle(unstageAllBtn);
    gAct.appendChild(unstageAllBtn);
    gAct.appendChild(el("span", { class: "git-count-pill", text: String(staged.length) }));
    gSummary.appendChild(gAct);
    gDet.appendChild(gSummary);

    const gBody = el("div", { class: "git-group-body" });
    for (const e of staged) gBody.appendChild(renderFileRow(root, e, true));
    gDet.appendChild(gBody);
    body.appendChild(gDet);
  }

  // Collapsible Unstaged / Untracked group
  if (unstaged.length) {
    const uKey = `${root}::changes`;
    const gDet = el("details", { class: "git-group" }) as HTMLDetailsElement;
    gDet.open = groupOpenState.get(uKey) ?? true;
    gDet.addEventListener("toggle", () => groupOpenState.set(uKey, gDet.open));

    const gSummary = el("summary", { class: "git-group-summary" }, [
      el("span", { text: "更改" }),
    ]);
    const gAct = el("span", { class: "git-group-actions" });
    const stageAllBtn = el("button", {
      type: "button",
      class: "btn btn-xs",
      text: "+",
      title: "暂存全部更改",
      onclick: () => stageFiles(root, [], true),
    });
    stopSummaryToggle(stageAllBtn);
    gAct.appendChild(stageAllBtn);
    gAct.appendChild(el("span", { class: "git-count-pill", text: String(unstaged.length) }));
    gSummary.appendChild(gAct);
    gDet.appendChild(gSummary);

    const gBody = el("div", { class: "git-group-body" });
    for (const e of unstaged) gBody.appendChild(renderFileRow(root, e, false));
    gDet.appendChild(gBody);
    body.appendChild(gDet);
  }

  if (!staged.length && !unstaged.length) {
    body.appendChild(el("div", {
      class: "muted small",
      text: `工作区干净 (${repo.branch || "HEAD"})`,
    }));
  }

  det.appendChild(body);
  return det;
}

const SVG_NS = "http://www.w3.org/2000/svg";

function svgEl(tag: string, attrs: Record<string, string | number>): SVGElement {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) {
    node.setAttribute(k, String(v));
  }
  return node;
}

function laneX(col: number): number {
  return col * LANE_W + 9;
}

interface GraphRowLayout {
  commit: any;
  col: number;
  color: string;
  incomingCount: number;
  beforeLanes: Array<{ hash: string | null; color: string }>;
  afterLanes: Array<{ hash: string | null; color: string }>;
  mergeInCols: Array<{ fromCol: number; color: string }>;
  branchOutCols: Array<{ toCol: number; color: string }>;
  maxCols: number;
}

function computeSwimlanes(commits: any[]): GraphRowLayout[] {
  const active: Array<{ hash: string | null; color: string }> = [];
  let nextColor = 0;
  const pickColor = () => LANE_COLORS[nextColor++ % LANE_COLORS.length];

  const rows: GraphRowLayout[] = [];
  let globalMax = 1;

  for (const c of commits) {
    const hash: string = c.full_hash || c.hash;
    const parents: string[] = c.parents || [];

    // Find all lanes currently awaiting this commit hash
    const matchCols: number[] = [];
    for (let i = 0; i < active.length; i++) {
      if (active[i].hash === hash) matchCols.push(i);
    }

    const beforeLanes = active.map((l) => ({ ...l }));
    let col: number;
    let color: string;
    const mergeInCols: Array<{ fromCol: number; color: string }> = [];

    if (matchCols.length > 0) {
      col = matchCols[0];
      color = active[col].color;
      // Extra incoming lanes converging into this commit
      for (let k = 1; k < matchCols.length; k++) {
        const mc = matchCols[k];
        mergeInCols.push({ fromCol: mc, color: active[mc].color });
        active[mc].hash = null;
      }
    } else {
      const free = active.findIndex((l) => l.hash === null);
      if (free >= 0) {
        col = free;
        color = c.is_incoming ? "#89d185" : pickColor();
        active[col] = { hash, color };
      } else {
        col = active.length;
        color = c.is_incoming ? "#89d185" : pickColor();
        active.push({ hash, color });
      }
    }

    const branchOutCols: Array<{ toCol: number; color: string }> = [];
    if (parents.length === 0) {
      active[col].hash = null;
    } else {
      // First parent continues down the same lane unless already tracked elsewhere
      const p0 = parents[0];
      const existingP0 = active.findIndex((l, idx) => idx !== col && l.hash === p0);
      if (existingP0 >= 0) {
        active[col].hash = null;
        branchOutCols.push({ toCol: existingP0, color });
      } else {
        active[col].hash = p0;
      }

      // Additional merge parents branch out to existing or new lanes
      for (let p = 1; p < parents.length; p++) {
        const ph = parents[p];
        const exist = active.findIndex((l) => l.hash === ph);
        if (exist >= 0) {
          branchOutCols.push({ toCol: exist, color: active[exist].color });
        } else {
          const empty = active.findIndex((l) => l.hash === null);
          const pColor = pickColor();
          if (empty >= 0) {
            active[empty] = { hash: ph, color: pColor };
            branchOutCols.push({ toCol: empty, color: pColor });
          } else {
            const newIdx = active.length;
            active.push({ hash: ph, color: pColor });
            branchOutCols.push({ toCol: newIdx, color: pColor });
          }
        }
      }
    }

    // Trim trailing null lanes
    while (active.length > 0 && active[active.length - 1].hash === null) {
      active.pop();
    }

    const afterLanes = active.map((l) => ({ ...l }));
    const maxCols = Math.max(col + 1, beforeLanes.length, afterLanes.length);
    if (maxCols > globalMax) globalMax = maxCols;

    rows.push({
      commit: c,
      col,
      color: c.is_incoming ? "#89d185" : color,
      incomingCount: matchCols.length,
      beforeLanes,
      afterLanes,
      mergeInCols,
      branchOutCols,
      maxCols,
    });
  }

  for (const r of rows) r.maxCols = Math.min(Math.max(globalMax, 1), 6);
  return rows;
}

function buildRowSvg(r: GraphRowLayout, svgWidth: number): SVGElement {
  const svg = svgEl("svg", {
    class: "git-graph-svg",
    width: svgWidth,
    height: ROW_H,
    viewBox: `0 0 ${svgWidth} ${ROW_H}`,
    "aria-hidden": "true",
  });
  const cx = laneX(r.col);
  const strokeDash = r.commit.is_incoming ? "2 2" : "";

  // Passthrough vertical rails for non-commit lanes
  const lanesN = Math.max(r.beforeLanes.length, r.afterLanes.length);
  for (let i = 0; i < lanesN; i++) {
    if (i === r.col) continue;
    const b = r.beforeLanes[i];
    const a = r.afterLanes[i];
    const isMergedIn = r.mergeInCols.some((m) => m.fromCol === i);
    const isBranchedOut = r.branchOutCols.some((m) => m.toCol === i);
    if (b?.hash && a?.hash && !isMergedIn) {
      svg.appendChild(svgEl("line", {
        x1: laneX(i), y1: 0, x2: laneX(i), y2: ROW_H,
        stroke: b.color, "stroke-width": 1.8, "stroke-linecap": "round",
      }));
    } else if (b?.hash && !isMergedIn) {
      svg.appendChild(svgEl("line", {
        x1: laneX(i), y1: 0, x2: laneX(i), y2: MID_Y,
        stroke: b.color, "stroke-width": 1.8,
      }));
    } else if (a?.hash && !isBranchedOut) {
      svg.appendChild(svgEl("line", {
        x1: laneX(i), y1: MID_Y, x2: laneX(i), y2: ROW_H,
        stroke: a.color, "stroke-width": 1.8,
      }));
    }
  }

  // Top half of commit's own lane
  if (r.incomingCount > 0) {
    const attrs: Record<string, string | number> = {
      x1: cx, y1: 0, x2: cx, y2: MID_Y,
      stroke: r.color, "stroke-width": 1.8,
    };
    if (strokeDash) attrs["stroke-dasharray"] = strokeDash;
    svg.appendChild(svgEl("line", attrs));
  }

  // Bottom half of commit's own lane
  if (r.afterLanes[r.col]?.hash) {
    const attrs: Record<string, string | number> = {
      x1: cx, y1: MID_Y, x2: cx, y2: ROW_H,
      stroke: r.color, "stroke-width": 1.8,
    };
    if (strokeDash) attrs["stroke-dasharray"] = strokeDash;
    svg.appendChild(svgEl("line", attrs));
  }

  // Converging curves from other lanes into commit
  for (const m of r.mergeInCols) {
    const fx = laneX(m.fromCol);
    svg.appendChild(svgEl("path", {
      d: `M ${fx} 0 C ${fx} ${MID_Y - 2}, ${cx} ${MID_Y - 5}, ${cx} ${MID_Y}`,
      fill: "none", stroke: m.color, "stroke-width": 1.8,
    }));
  }

  // Outgoing merge/branch curves from commit to parent lanes
  for (const b of r.branchOutCols) {
    const tx = laneX(b.toCol);
    svg.appendChild(svgEl("path", {
      d: `M ${cx} ${MID_Y} C ${cx} ${MID_Y + 6}, ${tx} ${MID_Y + 2}, ${tx} ${ROW_H}`,
      fill: "none", stroke: b.color, "stroke-width": 1.8,
    }));
  }

  // Commit node circle
  if (r.commit.is_head) {
    svg.appendChild(svgEl("circle", {
      cx, cy: MID_Y, r: 4.3,
      fill: "var(--surface)", stroke: r.color, "stroke-width": 2.2,
    }));
  } else if (r.commit.is_incoming) {
    svg.appendChild(svgEl("circle", {
      cx, cy: MID_Y, r: 3.5,
      fill: "#89d185",
    }));
  } else {
    svg.appendChild(svgEl("circle", {
      cx, cy: MID_Y, r: 3.3,
      fill: r.color,
    }));
  }
  return svg;
}

function buildIncomingSepRow(upstream: string, svgWidth: number): HTMLElement {
  const svg = svgEl("svg", {
    class: "git-graph-svg",
    width: svgWidth,
    height: ROW_H,
    viewBox: `0 0 ${svgWidth} ${ROW_H}`,
    "aria-hidden": "true",
  });
  const cx = laneX(0);
  svg.appendChild(svgEl("line", {
    x1: cx, y1: 0, x2: cx, y2: ROW_H,
    stroke: "#89d185", "stroke-width": 1.5, "stroke-dasharray": "2 2",
  }));
  svg.appendChild(svgEl("circle", {
    cx, cy: MID_Y, r: 4,
    fill: "var(--surface)", stroke: "#89d185", "stroke-width": 1.5, "stroke-dasharray": "2 2",
  }));
  return el("div", { class: "git-graph-incoming-sep" }, [
    svg,
    el("span", { text: `传入的更改 ${upstream}`.trim() }),
  ]);
}

function renderTimeline(): void {
  const sel = $("gitTimelineRepoSelect") as HTMLSelectElement | null;
  const scopeSel = $("gitTimelineScopeSelect") as HTMLSelectElement | null;
  const box = $("gitTimelineList");
  if (!box) return;

  if (sel) {
    const nameCounts = new Map<string, number>();
    for (const r of allRepos) {
      const n = r.name || "";
      nameCounts.set(n, (nameCounts.get(n) || 0) + 1);
    }
    sel.replaceChildren();
    for (const r of allRepos) {
      const dup = (nameCounts.get(r.name || "") || 0) > 1;
      const label = dup && r.rel_path ? `${r.name} (${r.rel_path})` : (r.name || r.root);
      const opt = el("option", { value: r.root, text: label }) as HTMLOptionElement;
      if (r.root === selectedTimelineRepoRoot) opt.selected = true;
      sel.appendChild(opt);
    }
  }

  box.replaceChildren();
  const repo = allRepos.find((r) => r.root === selectedTimelineRepoRoot) || allRepos[0];
  if (!repo) {
    box.textContent = "未检测到 Git 仓库。";
    return;
  }

  const scope = scopeSel?.value || "all";
  let commits: any[] = repo.graph || [];
  if (scope === "current") {
    commits = commits.filter((c) => c.on_current_branch !== false);
  }
  if (!commits.length) {
    box.textContent = repo.unborn ? "尚无提交记录（unborn 分支）。" : "暂无提交记录。";
    return;
  }

  const layout = computeSwimlanes(commits);
  const svgWidth = Math.max(18, (layout[0]?.maxCols || 1) * LANE_W + 6);

  let sawIncoming = false;
  let emittedSep = false;
  for (const r of layout) {
    const c = r.commit;
    if (c.is_incoming) {
      sawIncoming = true;
    } else if (sawIncoming && !emittedSep) {
      emittedSep = true;
      box.appendChild(buildIncomingSepRow(repo.upstream || "", svgWidth));
    }

    const refsWrap = el("span", { class: "git-graph-refs" });
    for (const rf of c.refs || []) {
      const cls = rf.kind === "head"
        ? "git-ref-pill git-ref-head"
        : rf.kind === "remote"
          ? "git-ref-pill git-ref-remote"
          : rf.kind === "tag"
            ? "git-ref-pill git-ref-tag"
            : "git-ref-pill git-ref-local";
      const prefix = rf.kind === "head" ? "◎ " : rf.kind === "remote" ? "☁ " : rf.kind === "tag" ? "🏷 " : "";
      refsWrap.appendChild(el("span", { class: cls, text: `${prefix}${rf.name}`, title: rf.name }));
    }

    const rowCls = c.is_head
      ? "git-graph-row head"
      : c.is_incoming
        ? "git-graph-row incoming"
        : "git-graph-row";

    box.appendChild(el("button", {
      type: "button",
      class: rowCls,
      title: `${c.hash} · ${c.subject}\n${c.author} · ${c.relative_time}`,
      onclick: () => openCommitDetail(repo.root, c.hash, c.subject),
    }, [
      buildRowSvg(r, svgWidth),
      el("span", { class: "git-graph-main" }, [
        el("span", { class: "git-graph-subject", text: c.subject || "(no message)" }),
        c.author ? el("span", { class: "git-graph-author", text: c.author }) : null,
      ]),
      (c.refs || []).length ? refsWrap : null,
    ]));
  }
}

export async function loadGitStatus(): Promise<void> {
  const container = $("gitReposContainer");
  const totalBadge = $("gitTotalCount");
  const activityCount = $("gitActivityCount");
  activityCount.hidden = true;
  if (!container) return;

  const p = gitTargetPath();
  const url = p ? `/api/project/git?path=${encodeURIComponent(p)}` : "/api/project/git";
  const { json } = await api(url);
  container.replaceChildren();

  if (!json.ok || !json.data) {
    allRepos = [];
    if (totalBadge) totalBadge.textContent = "0";
    container.textContent = "Git 状态读取失败。";
    renderTimeline();
    return;
  }

  const d = json.data;
  allRepos = [
    ...(d.is_repo ? [d] : []),
    ...((d.submodules || []).filter((s: any) => s.is_repo)),
  ];

  if (!allRepos.length) {
    if (totalBadge) totalBadge.textContent = "0";
    container.textContent = "当前目录及子目录未检测到 Git 仓库。";
    renderTimeline();
    return;
  }

  const totalEntries = allRepos.reduce((acc, r) => acc + (r.entries?.length || 0), 0);
  if (totalBadge) totalBadge.textContent = String(totalEntries);
  activityCount.textContent = String(totalEntries);
  activityCount.hidden = !totalEntries;

  if (!selectedTimelineRepoRoot || !allRepos.some((r) => r.root === selectedTimelineRepoRoot)) {
    selectedTimelineRepoRoot = allRepos[0].root;
  }

  allRepos.forEach((repo, idx) => {
    container.appendChild(renderRepoNode(repo, idx === 0));
  });
  renderTimeline();
}

export async function stageFiles(repoRoot: string, files: string[], all: boolean): Promise<void> {
  const { json } = await api("/api/project/git/stage", {
    method: "POST",
    body: JSON.stringify({ path: repoRoot, files, all }),
  });
  if (!json.ok) {
    setStatus(`暂存失败: ${json.error?.message || "error"}`);
    logEvent(`Git stage failed: ${json.error?.message || "error"}`, "error");
    return;
  }
  setStatus(all ? "已暂存全部更改" : `已暂存 ${files.join(", ")}`);
  await loadGitStatus();
}

export async function unstageFiles(repoRoot: string, files: string[], all: boolean): Promise<void> {
  const { json } = await api("/api/project/git/unstage", {
    method: "POST",
    body: JSON.stringify({ path: repoRoot, files, all }),
  });
  if (!json.ok) {
    setStatus(`取消暂存失败: ${json.error?.message || "error"}`);
    logEvent(`Git unstage failed: ${json.error?.message || "error"}`, "error");
    return;
  }
  setStatus(all ? "已取消全部暂存" : `已取消暂存 ${files.join(", ")}`);
  await loadGitStatus();
}

export async function discardFile(repoRoot: string, file: string, untracked: boolean): Promise<void> {
  const msg = untracked
    ? `确定删除未跟踪文件 "${file}"？此操作不可撤销。`
    : `确定放弃 "${file}" 的未暂存修改？`;
  if (!window.confirm(msg)) return;
  const { json } = await api("/api/project/git/discard", {
    method: "POST",
    body: JSON.stringify({ path: repoRoot, file, untracked }),
  });
  if (!json.ok) {
    setStatus(`放弃失败: ${json.error?.message || "error"}`);
    logEvent(`Git discard failed: ${json.error?.message || "error"}`, "error");
    return;
  }
  setStatus(`已放弃 ${file}`);
  await loadGitStatus();
}

export async function commitChanges(repoRoot: string, inputEl: HTMLTextAreaElement): Promise<void> {
  const message = inputEl.value.trim();
  if (!message) {
    setStatus("请输入提交说明。");
    inputEl.focus();
    return;
  }
  const { json } = await api("/api/project/git/commit", {
    method: "POST",
    body: JSON.stringify({ path: repoRoot, message, amend: false }),
  });
  if (!json.ok) {
    setStatus(`提交失败: ${json.error?.message || "error"}`);
    logEvent(`Git commit failed: ${json.error?.message || "error"}`, "error");
    return;
  }
  commitDrafts.delete(repoRoot);
  inputEl.value = "";
  const h = json.data?.hash || "";
  setStatus(`已提交 ${h}`);
  logEvent(`Git commit ${h}: ${json.data?.summary || message}`, "ok");
  await loadGitStatus();
}

export async function switchBranch(repoRoot: string, branch: string, create = false): Promise<void> {
  if (!branch.trim()) return;
  const { json } = await api("/api/project/git/branch", {
    method: "POST",
    body: JSON.stringify({ path: repoRoot, branch: branch.trim(), create }),
  });
  if (!json.ok) {
    setStatus(`分支切换失败: ${json.error?.message || "error"}`);
    logEvent(`Git branch failed: ${json.error?.message || "error"}`, "error");
    await loadGitStatus();
    return;
  }
  setStatus(create ? `已创建并切换至 ${branch}` : `已切换至 ${branch}`);
  logEvent(`Git branch -> ${branch} (create=${create})`, "ok");
  await loadGitStatus();
}

export function openCreateBranchDialog(repoRoot?: string): void {
  const dlg = $("gitBranchDialog") as HTMLDialogElement | null;
  if (!dlg) return;
  branchDialogRepoRoot = repoRoot || selectedTimelineRepoRoot || allRepos[0]?.root || "";
  ($("gitNewBranchInput") as HTMLInputElement).value = "";
  dlg.showModal();
}

function renderDiffText(pre: HTMLElement, diff: string): void {
  pre.replaceChildren();
  if (!diff.trim()) {
    pre.textContent = "（无差异内容）";
    return;
  }
  for (const line of diff.split("\n")) {
    let cls = "diff-line";
    if (line.startsWith("+") && !line.startsWith("+++")) cls += " diff-add";
    else if (line.startsWith("-") && !line.startsWith("---")) cls += " diff-del";
    else if (line.startsWith("@@") || line.startsWith("diff --git") || line.startsWith("commit ")) {
      cls += " diff-hunk";
    }
    pre.appendChild(el("span", { class: cls, text: line || " " }));
  }
}

export async function openGitDiff(repoRoot: string, file: string, staged: boolean): Promise<void> {
  const dlg = $("gitDiffDialog") as HTMLDialogElement | null;
  if (!dlg) return;
  diffState = { repoRoot, file, staged, isStaged: staged };
  $("git-diff-title").textContent = `Git Diff · ${file} (${staged ? "已暂存" : "工作区"})`;
  $("gitDiffToggleStagedBtn").hidden = false;
  $("gitDiffStageBtn").hidden = false;
  $("gitDiffStageBtn").textContent = staged ? "取消暂存" : "暂存此文件";
  const { json } = await api("/api/project/git/diff", {
    method: "POST",
    body: JSON.stringify({ path: repoRoot, file, staged }),
  });
  const pre = $("gitDiffView");
  if (!json.ok) {
    pre.textContent = `Diff 加载失败: ${json.error?.message || "error"}`;
  } else {
    renderDiffText(pre, json.data?.diff || "");
  }
  if (!dlg.open) dlg.showModal();
}

export async function openCommitDetail(repoRoot: string, hash: string, subject: string): Promise<void> {
  const dlg = $("gitDiffDialog") as HTMLDialogElement | null;
  if (!dlg) return;
  diffState = null;
  $("git-diff-title").textContent = `Commit ${hash} · ${subject}`;
  $("gitDiffToggleStagedBtn").hidden = true;
  $("gitDiffStageBtn").hidden = true;
  const { json } = await api("/api/project/git/show", {
    method: "POST",
    body: JSON.stringify({ path: repoRoot, hash }),
  });
  const pre = $("gitDiffView");
  if (!json.ok) {
    pre.textContent = `提交详情加载失败: ${json.error?.message || "error"}`;
  } else {
    renderDiffText(pre, json.data?.diff || "");
  }
  if (!dlg.open) dlg.showModal();
}

export function initGitEvents(): void {
  const changesPane = $("gitChangesPane") as HTMLElement | null;
  const timelinePane = $("gitTimelinePane") as HTMLElement | null;

  $("gitChangesToggle")?.addEventListener("click", () => {
    if (!changesPane) return;
    changesPane.dataset.open = changesPane.dataset.open === "false" ? "true" : "false";
    syncPaneSplitLayout();
  });
  $("gitTimelineToggle")?.addEventListener("click", () => {
    if (!timelinePane) return;
    timelinePane.dataset.open = timelinePane.dataset.open === "false" ? "true" : "false";
    syncPaneSplitLayout();
  });

  // Draggable vertical splitter between 更改 and 时间线
  const splitter = $("gitPaneSplitter") as HTMLElement | null;
  const host = $("gitSidebarPanes") as HTMLElement | null;
  if (splitter && host) {
    let dragging = false;
    splitter.addEventListener("pointerdown", (e: PointerEvent) => {
      dragging = true;
      splitter.classList.add("dragging");
      splitter.setPointerCapture?.(e.pointerId);
      e.preventDefault();
    });
    splitter.addEventListener("pointermove", (e: PointerEvent) => {
      if (!dragging) return;
      const rect = host.getBoundingClientRect();
      if (rect.height < 120) return;
      const raw = (e.clientY - rect.top) / rect.height;
      changesRatio = Math.max(0.18, Math.min(0.82, raw));
      syncPaneSplitLayout();
    });
    const endDrag = () => {
      if (!dragging) return;
      dragging = false;
      splitter.classList.remove("dragging");
    };
    splitter.addEventListener("pointerup", endDrag);
    splitter.addEventListener("pointercancel", endDrag);
  }
  syncPaneSplitLayout();

  $("gitTimelineRepoSelect")?.addEventListener("change", (e: any) => {
    selectedTimelineRepoRoot = e.target.value;
    renderTimeline();
  });
  $("gitTimelineScopeSelect")?.addEventListener("change", renderTimeline);
  $("gitTimelineHeadBtn")?.addEventListener("click", () => {
    const headRow = $("gitTimelineList")?.querySelector?.(".git-graph-row.head") as HTMLElement | null;
    headRow?.scrollIntoView({ block: "center", behavior: "smooth" });
  });
  $("gitTimelineRefreshBtn")?.addEventListener("click", loadGitStatus);

  $("gitBranchDialog")?.addEventListener("close", () => {
    const dlg = $("gitBranchDialog") as HTMLDialogElement;
    const val = dlg.returnValue;
    dlg.returnValue = "";
    if (val === "create") {
      const name = ($("gitNewBranchInput") as HTMLInputElement).value.trim();
      if (name && branchDialogRepoRoot) switchBranch(branchDialogRepoRoot, name, true);
    }
  });
  $("gitDiffToggleStagedBtn")?.addEventListener("click", () => {
    if (diffState) openGitDiff(diffState.repoRoot, diffState.file, !diffState.staged);
  });
  $("gitDiffStageBtn")?.addEventListener("click", async () => {
    if (!diffState) return;
    if (diffState.isStaged) await unstageFiles(diffState.repoRoot, [diffState.file], false);
    else await stageFiles(diffState.repoRoot, [diffState.file], false);
    ($("gitDiffDialog") as HTMLDialogElement).close();
  });
}
