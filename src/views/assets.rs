//! 内嵌的 CSS / JS 常量（工具窗口面板 + 全局搜索）。
//!
//! HTML body 在沙箱 frame 中运行，仅允许内联脚本与样式，因此 CSS/JS 都以字符串
//! 常量内嵌。页面通过 `openidea.postMessage` 上报操作、`openidea.onMessage` 接收
//! Rust 回复；Rust 侧是数据与持久化的权威。

/// 工具窗口面板样式。
pub const PANEL_CSS: &str = r#"
:root {
  color-scheme: light dark;
}
* { box-sizing: border-box; }
html, body { margin: 0; padding: 0; height: 100%; overflow: hidden; }
body {
  font-family: var(--openidea-font-ui, system-ui, "Segoe UI", sans-serif);
  font-size: var(--openidea-font-size, 13px);
  color: var(--openidea-fg, #1f2328);
  background: var(--openidea-bg, #ffffff);
  display: flex; flex-direction: column;
}
button {
  font: inherit; color: var(--openidea-fg, #1f2328);
  background: var(--openidea-bg-elevated, #f6f7f8);
  border: 1px solid var(--openidea-border, #d1d5da);
  border-radius: 4px; padding: 4px 10px; cursor: pointer;
}
button:hover { background: var(--openidea-bg-hover, #eef0f2); }
button.primary {
  background: var(--openidea-accent, #0969da);
  color: var(--openidea-fg-on-accent, #fff);
  border-color: transparent;
}
button:disabled { opacity: .5; cursor: default; }
.spacer { flex: 1; }

/* ---- 顶部操作条 ---- */
.toolbar, .filterbar, .actionbar {
  display: flex; align-items: center; gap: 6px;
  padding: 6px 8px; border-bottom: 1px solid var(--openidea-border, #e5e7eb);
  flex: 0 0 auto;
}
.popup-anchor { position: relative; }
.popup {
  position: absolute; top: calc(100% + 4px); left: 0; z-index: 20;
  min-width: 200px; max-height: 320px; overflow: auto;
  background: var(--openidea-bg-elevated, #fff);
  border: 1px solid var(--openidea-border, #d1d5da); border-radius: 6px;
  box-shadow: 0 8px 24px rgba(0,0,0,.18); padding: 6px; display: none;
}
.popup.open { display: block; }
.popup .pm { padding: 3px 6px; cursor: pointer; border-radius: 4px; white-space: nowrap; }
.popup .pm:hover { background: var(--openidea-bg-hover, #eef0f2); }
.popup .pm.checked::before { content: "✓ "; color: var(--openidea-accent, #0969da); }
.popup .hd { display: flex; gap: 4px; border-bottom: 1px solid var(--openidea-border,#e5e7eb); padding-bottom: 4px; margin-bottom: 4px; }

/* ---- 过滤条 ---- */
.filterbar input[type="text"] {
  flex: 0 1 260px; min-width: 120px; padding: 4px 8px;
  border: 1px solid var(--openidea-border, #d1d5da); border-radius: 4px;
  background: var(--openidea-bg-input, #fff); color: var(--openidea-fg, #1f2328);
}
.filterbar label { display: inline-flex; align-items: center; gap: 4px; white-space: nowrap; }

/* ---- 表格 ---- */
.tablewrap { flex: 1 1 auto; overflow: auto; position: relative; }
table.grid { border-collapse: separate; border-spacing: 0; table-layout: fixed; width: max-content; min-width: 100%; }
thead th {
  position: sticky; top: 0; z-index: 3;
  background: var(--openidea-bg-elevated, #f6f7f8);
  border-bottom: 1px solid var(--openidea-border, #d1d5da);
  border-right: 1px solid var(--openidea-border, #e5e7eb);
  text-align: left; font-weight: 600; padding: 4px 8px; user-select: none;
  white-space: nowrap;
}
tbody td {
  border-bottom: 1px solid var(--openidea-border, #ececec);
  border-right: 1px solid var(--openidea-border, #f0f0f0);
  padding: 2px 8px; vertical-align: top; white-space: nowrap;
  overflow: hidden; text-overflow: ellipsis;
}
th.col-index, td.col-index { position: sticky; left: 0; z-index: 2; background: var(--openidea-bg-elevated, #f6f7f8); text-align: center; }
th.col-check, td.col-check { position: sticky; left: 56px; z-index: 2; background: var(--openidea-bg-elevated, #f6f7f8); text-align: center; }
td.col-check { background: var(--openidea-bg, #fff); }
tbody tr:hover td { background: var(--openidea-bg-hover, rgba(127,127,127,.12)); }
/* 选中行：蓝底 + 左侧强调条，显式覆盖状态底色，让选中始终可辨识 */
tbody tr.selected td,
tbody tr.selected td.st-synced,
tbody tr.selected td.st-modified { background: var(--openidea-bg-selected, rgba(9,105,218,.30)); box-shadow: inset 3px 0 0 var(--openidea-accent, #0969da); }
tbody td.col-check.selected { background: var(--openidea-bg-selected, rgba(9,105,218,.30)); }

/* 状态底色（SYNCED 绿 / MODIFIED 蓝-黄） */
[data-theme="light"] td.st-synced { background: #e8fae8; }
[data-theme="light"] td.st-modified { background: #dcebfc; }
[data-theme="dark"] td.st-synced { background: #324b32; }
[data-theme="dark"] td.st-modified { background: #37455f; }

/* 两行单元格 */
.cell2 { display: flex; flex-direction: column; padding: 2px 0; }
.cell2 .l1 { font-weight: 500; }
.cell2 .l2 { font-size: 11px; color: var(--openidea-fg-muted, #656d76); display: flex; align-items: center; gap: 6px; min-height: 16px; }
.method-chip {
  display: inline-block; font-size: 10px; line-height: 14px; padding: 0 6px;
  border-radius: 9px; border: 1px solid currentColor; opacity: .9; letter-spacing: .3px;
}
.m-GET { color: #2e7d32; }
.m-POST { color: #1565c0; }
.m-PUT { color: #ef6c00; }
.m-DELETE { color: #c62828; }
.m-other { color: #616161; }
[data-theme="dark"] .m-GET { color: #7bc86c; }
[data-theme="dark"] .m-POST { color: #7aa7e8; }
[data-theme="dark"] .m-PUT { color: #e8a05a; }
[data-theme="dark"] .m-DELETE { color: #e87979; }

td.col-parameters { font-family: var(--openidea-font-mono, ui-monospace, monospace); font-size: 12px; color: var(--openidea-fg-muted, #52575d); }
th .col-resize {
  position: absolute; top: 0; right: -3px; width: 6px; height: 100%; cursor: col-resize;
}
th { position: relative; }
td.empty-row, th.empty-row { text-align: center; color: var(--openidea-fg-muted, #656d76); padding: 20px 8px; }

/* ---- 上下文菜单 ---- */
.ctxmenu {
  position: fixed; z-index: 50; min-width: 170px; padding: 4px;
  background: var(--openidea-bg-elevated, #fff);
  border: 1px solid var(--openidea-border, #d1d5da); border-radius: 6px;
  box-shadow: 0 8px 24px rgba(0,0,0,.2); display: none;
}
.ctxmenu.open { display: block; }
.ctxmenu .ci { padding: 6px 10px; cursor: pointer; border-radius: 4px; white-space: nowrap; }
.ctxmenu .ci:hover { background: var(--openidea-bg-hover, #eef0f2); }

/* ---- 状态栏 ---- */
.statusbar {
  display: flex; align-items: center; gap: 12px; padding: 4px 8px;
  border-top: 1px solid var(--openidea-border, #e5e7eb); flex: 0 0 auto;
}
.statusbar .hint { color: var(--openidea-fg-muted, #656d76); font-size: 11px; }
.statusbar .time { color: var(--openidea-fg-muted, #656d76); font-size: 11px; }
"#;

/// 工具窗口面板脚本。
pub const PANEL_JS: &str = r#"
(function () {
  "use strict";
  var DATA = window.__MYHOPE__ || { rows: [], columns: [], labels: {} };
  var L = DATA.labels || {};
  var rows = DATA.rows || [];
  var columns = DATA.columns || [];
  var hidden = {}; DATA.hidden.forEach(function (id) { hidden[id] = true; });
  var widths = {}; Object.keys(DATA.widths || {}).forEach(function (id) { widths[id] = DATA.widths[id]; });
  var selectedProjects = {}; DATA.selectedProjects.forEach(function (p) { selectedProjects[p] = true; });
  var allProjects = DATA.projects || [];
  var sortCol = null, sortDesc = false;
  if (DATA.sort && DATA.sort.column) { sortCol = DATA.sort.column; sortDesc = !!DATA.sort.descending; }
  var checked = {}; (DATA.checked || []).forEach(function (k) { checked[k] = true; });
  var selectedKey = DATA.selectedKey || null; var selectedCell = null;
  var selectedRowEl = null;

  function post(msg) { try { window.openidea.postMessage(JSON.stringify(msg)); } catch (e) { /* preview */ } }
  function el(tag, cls, text) {
    var n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  }
  function esc(s) { return String(s == null ? "" : s); }

  var body = document.body;
  var root = document.getElementById("root");
  var statusBar = document.getElementById("status");
  var timeEl = document.getElementById("time");

  function clock() {
    if (!timeEl) return;
    timeEl.textContent = new Date().toLocaleTimeString();
  }
  setInterval(clock, 1000); clock();

  // ---- 状态快照回传（Rust 持久化，列宽/列显隐/项目选择/过滤/排序/勾选） ----
  function currentState() {
    return {
      filter: filterInput ? filterInput.value : "",
      syncedOnly: syncedOnly ? syncedOnly.checked : false,
      sort: sortCol ? { column: sortCol, descending: sortDesc } : null,
      checked: Object.keys(checked),
      selectedKey: selectedKey,
      hidden: Object.keys(hidden),
      widths: widths,
      projects: Object.keys(selectedProjects)
    };
  }
  function persistState() { post({ op: "state", state: currentState() }); }

  // ---- 工具栏按钮 ----
  document.getElementById("btn-refresh").addEventListener("click", function () {
    post({ op: "refresh" });
  });
  document.getElementById("btn-settings").addEventListener("click", function () {
    post({ op: "settings" });
  });
  document.getElementById("btn-export").addEventListener("click", function () {
    selectedCell = null;
    post({ op: "export" });
  });
  document.getElementById("btn-sync").addEventListener("click", function () {
    post({ op: "sync-selected" });
  });
  document.getElementById("btn-check").addEventListener("click", function () {
    post({ op: "check-sync" });
  });

  // ---- 项目选择弹层 ----
  var projectWrap = document.getElementById("project-anchor");
  var projectPop = document.getElementById("project-pop");
  var projectBtn = document.getElementById("btn-projects");
  // 按钮标题：0 选中=「项目:全部」，1 个=「项目:name」，多个=「项目:第一个 +」（首个为最先勾选的）
  function updateProjectLabel() {
    if (!projectBtn) return;
    var keys = Object.keys(selectedProjects);
    var tpl = keys.length === 0 ? (L.project_all || "Project: All")
      : keys.length === 1 ? (L.project_single || "Project: {0}")
      : (L.project_multi || "Project: {0} +");
    projectBtn.textContent = tpl.replace("{0}", keys[0] || "");
  }
  function rebuildProjectPop() {
    projectPop.textContent = "";
    var header = el("div", "hd");
    // 「全部项目」：当前全部选中→全不选，否则全部选中（对齐旧插件 showProjectPopup）
    var allBtn = el("button", null, L.project_all_popup || "All Projects");
    allBtn.addEventListener("click", function (e) {
      e.stopPropagation();
      var allSelected = allProjects.every(function (p) { return selectedProjects[p]; });
      Object.keys(selectedProjects).forEach(function (k) { delete selectedProjects[k]; });
      if (!allSelected) allProjects.forEach(function (p) { selectedProjects[p] = true; });
      rebuildProjectPop(); render(); persistState();
    });
    header.appendChild(allBtn);
    // 「反选」：翻转每个项目勾选态（对齐旧插件 showProjectPopup）
    var invBtn = el("button", null, L.project_invert || "Invert");
    invBtn.addEventListener("click", function (e) {
      e.stopPropagation();
      allProjects.forEach(function (p) {
        if (selectedProjects[p]) delete selectedProjects[p]; else selectedProjects[p] = true;
      });
      rebuildProjectPop(); render(); persistState();
    });
    header.appendChild(invBtn);
    projectPop.appendChild(header);
    allProjects.forEach(function (p) {
      var item = el("div", "pm" + (selectedProjects[p] ? " checked" : ""), p);
      item.addEventListener("click", function (e) {
        // 多选：阻止冒泡到 document 的关闭回调，保持下拉打开；点下拉外部（失去焦点）才关闭
        e.stopPropagation();
        if (selectedProjects[p]) delete selectedProjects[p]; else selectedProjects[p] = true;
        rebuildProjectPop(); render(); persistState();
      });
      projectPop.appendChild(item);
    });
    updateProjectLabel();
  }
  projectBtn.addEventListener("click", function (e) {
    e.stopPropagation();
    rebuildProjectPop();
    projectPop.classList.toggle("open");
  });
  document.addEventListener("click", function () { projectPop.classList.remove("open"); columnPop.classList.remove("open"); });

  // 全选/反选（作用范围=当前可见行，与旧插件 selectAll/invertSelection 一致；改完重绘勾选态）
  document.getElementById("btn-select-all").addEventListener("click", function () {
    var list = visibleSortedRows();
    list.forEach(function (r) { checked[r.key] = true; });
    render();
    persistState();
  });
  document.getElementById("btn-invert").addEventListener("click", function () {
    var list = visibleSortedRows();
    list.forEach(function (r) { if (checked[r.key]) delete checked[r.key]; else checked[r.key] = true; });
    render();
    persistState();
  });

  // ---- 过滤条 ----
  var filterInput = document.getElementById("filter");
  var syncedOnly = document.getElementById("synced-only");
  var debounce = null;
  function scheduleFilter() {
    if (debounce) clearTimeout(debounce);
    debounce = setTimeout(function () { render(); if (sortCol || filterInput.value) persistState(); }, 150);
  }
  filterInput.addEventListener("input", scheduleFilter);
  syncedOnly.addEventListener("change", function () { render(); persistState(); });

  // ---- 列显隐弹层 ----
  var columnPop = document.getElementById("column-pop");
  document.getElementById("btn-columns").addEventListener("click", function (e) {
    e.stopPropagation();
    rebuildColumnPop();
    columnPop.classList.toggle("open");
  });
  function rebuildColumnPop() {
    columnPop.textContent = "";
    columns.forEach(function (c) {
      if (!c.toggleable) return;
      var item = el("div", "pm" + (!hidden[c.id] ? " checked" : ""), c.title);
      item.addEventListener("click", function () {
        if (hidden[c.id]) delete hidden[c.id]; else hidden[c.id] = true;
        rebuildColumnPop(); render(); persistState();
      });
      columnPop.appendChild(item);
    });
  }

  // ---- 排序 ----
  var headerRow = document.getElementById("headrow");
  function renderHeader() {
    headerRow.textContent = "";
    columns.forEach(function (c) {
      if (hidden[c.id]) return;
      var th = el("th", "col-" + c.id, (c.title || c.id) + (sortCol === c.id ? (sortDesc ? " ↓" : " ↑") : ""));
      if (c.id === "index") th.classList.add("col-index");
      if (c.id === "check") th.classList.add("col-check");
      th.style.width = (widths[c.id] || c.width) + "px";
      th.addEventListener("click", function (e) {
        if (e.target.classList.contains("col-resize")) return;
        if (sortCol === c.id) sortDesc = !sortDesc; else { sortCol = c.id; sortDesc = false; }
        renderHeader(); render(); persistState();
      });
      var drag = el("div", "col-resize");
      drag.addEventListener("mousedown", function (ev) {
        ev.preventDefault(); ev.stopPropagation();
        var startX = ev.clientX, startW = widths[c.id] || c.width;
        function move(me) {
          var w = Math.max((c.id === "index" ? 32 : 40), startW + me.clientX - startX);
          widths[c.id] = Math.round(w);
          th.style.width = w + "px";
        }
        function up() {
          document.removeEventListener("mousemove", move);
          document.removeEventListener("mouseup", up);
          persistState();
        }
        document.addEventListener("mousemove", move);
        document.addEventListener("mouseup", up);
      });
      th.appendChild(drag);
      headerRow.appendChild(th);
    });
  }
  // ---- 行匹配与排序 ----
  function rowMatches(r, filter) {
    var raw = filter.trim();
    var exclude = raw.charAt(0) === "^";
    var term = (exclude ? raw.slice(1) : raw).toLowerCase();
    if (!term) return true;
    var hay = [r.path, r.method, r.controller, r.params, r.project]
      .concat([r.desc, r.apiTag]).join("\n").toLowerCase();
    var hit = hay.indexOf(term) >= 0;
    return exclude ? !hit : hit;
  }
  function visibleRows() {
    var filter = filterInput.value;
    var only = syncedOnly.checked;
    return rows.filter(function (r) {
      if (!rowMatches(r, filter)) return false;
      if (only && r.status !== "SYNCED") return false;
      var plist = Object.keys(selectedProjects);
      if (plist.length && plist.indexOf(r.project) < 0) return false;
      return true;
    });
  }
  function visibleSortedRows() {
    var list = visibleRows();
    if (!sortCol) return list;
    list.sort(function (a, b) {
      var va = sortCol === "index" ? a.index : String(a[sortCol] || "").toLowerCase();
      var vb = sortCol === "index" ? b.index : String(b[sortCol] || "").toLowerCase();
      var c;
      if (sortCol === "index") c = va - vb; else c = va < vb ? -1 : va > vb ? 1 : 0;
      return sortDesc ? -c : c;
    });
    return list;
  }

  // ---- 表格渲染 ----
  var tbody = document.getElementById("tbody");
  function render() {
    var list = visibleSortedRows();
    renderHeader(); // 列显隐变化时同步重绘表头，避免表头/单元格错位
    tbody.textContent = "";
    if (!list.length) {
      var tr = el("tr"); var td = el("td", "empty-row", rows.length ? (L.filter_no_match || "No matching rows") : (L.status_ready || "Ready"));
      td.colSpan = columns.filter(function (c) { return !hidden[c.id]; }).length || 1;
      tr.appendChild(td); tbody.appendChild(tr);
      renderStats(list);
      return;
    }
    list.forEach(function (r, idx) {
      var tr = el("tr");
      tr.dataset.key = r.key;
      var cell = function (c) {
        var td = el("td", "col-" + c.id);
        td.dataset.copy = "";
        if (c.id === "index") { td.textContent = String(idx + 1); td.dataset.copy = String(idx + 1); }
        else if (c.id === "check") {
          var cb = el("input"); cb.type = "checkbox"; cb.style.transform = "translateY(1px)";
          cb.checked = !!checked[r.key];
          cb.addEventListener("change", function () { if (cb.checked) checked[r.key] = true; else delete checked[r.key]; renderStats(list); persistState(); });
          td.appendChild(cb); td.dataset.copy = cb.checked ? "true" : "false";
        }
        else if (c.id === "path") {
          var cell2 = el("div", "cell2");
          cell2.appendChild(el("div", "l1", r.path));
          var l2 = el("div", "l2");
          var chip = el("span", "method-chip m-" + (r.method === "GET" ? "GET" : r.method === "POST" ? "POST" : r.method === "PUT" ? "PUT" : r.method === "DELETE" ? "DELETE" : "other"), r.method);
          l2.appendChild(chip);
          if (r.desc) l2.appendChild(el("span", null, r.desc));
          cell2.appendChild(l2);
          td.appendChild(cell2);
          td.dataset.copy = r.path + (r.desc ? " " + r.desc : "");
        }
        else if (c.id === "controller") {
          var cell2b = el("div", "cell2");
          cell2b.appendChild(el("div", "l1", r.controller));
          if (r.apiTag) cell2b.appendChild(el("div", "l2", r.apiTag));
          td.appendChild(cell2b);
          td.dataset.copy = r.controller + (r.apiTag ? " " + r.apiTag : "");
        }
        else if (c.id === "method") { td.textContent = r.method; td.dataset.copy = r.method; }
        else if (c.id === "parameters") { td.textContent = r.params || ""; td.title = r.params || ""; td.dataset.copy = r.params || ""; }
        else if (c.id === "project") { td.textContent = r.project; td.dataset.copy = r.project; }
        if (r.status === "SYNCED") td.classList.add("st-synced");
        else if (r.status === "MODIFIED") td.classList.add("st-modified");
        return td;
      };
      columns.forEach(function (c) {
        if (hidden[c.id]) return;
        var td = cell(c);
        td.addEventListener("click", function () {
          // O(1) 切换选中行：只操作上一次选中的行与本次点击行，避免对几千行逐个 querySelector。
          if (selectedRowEl) selectedRowEl.classList.remove("selected");
          selectedRowEl = tr;
          tr.classList.add("selected");
          selectedKey = r.key; selectedCell = { key: r.key, col: c.id, text: td.dataset.copy || td.textContent };
        });
        td.addEventListener("dblclick", function () { post({ op: "activate", key: r.key }); });
        td.addEventListener("contextmenu", function (ev) { ev.preventDefault(); showContext(ev.clientX, ev.clientY, r); });
        tr.appendChild(td);
      });
      tbody.appendChild(tr);
    });
    renderStats(list);
  }

  // ---- 统计 ----
  function renderStats(list) {
    var sel = 0, unsel = 0, synced = 0, unsynced = 0;
    list.forEach(function (r) { if (checked[r.key]) sel++; else unsel++; if (r.status === "SYNCED") synced++; else unsynced++; });
    var fmt = (L.button_stats_format || "Sel {0}  Unsel {1}  |  Synced {2}  Unsynced {3}")
      .replace("{0}", sel).replace("{1}", unsel).replace("{2}", synced).replace("{3}", unsynced);
    var st = document.getElementById("stats");
    if (st) st.textContent = fmt;
  }

  // ---- 上下文菜单 ----
  var ctxMenu = document.getElementById("ctxmenu");
  var ctxRow = null;
  function showContext(x, y, row) {
    ctxRow = row;
    ctxMenu.textContent = "";
    [["url", L.ctx_copy_url || "Copy full URL"], ["path", L.ctx_copy_path || "Copy path"],
     ["curl", L.ctx_copy_curl || "Copy as cURL"], ["json", L.ctx_copy_json || "Copy JSON"]].forEach(function (pair) {
      var item = el("div", "ci", pair[1]);
      item.addEventListener("click", function () { post({ op: "copy-endpoint", key: ctxRow.key, kind: pair[0] }); closeContext(); });
      ctxMenu.appendChild(item);
    });
    ctxMenu.style.left = x + "px"; ctxMenu.style.top = y + "px";
    ctxMenu.classList.add("open");
  }
  function closeContext() { ctxMenu.classList.remove("open"); ctxRow = null; }
  document.addEventListener("contextmenu", function (ev) { if (!ctxMenu.classList.contains("open")) ev.preventDefault(); closeContext(); });

  // ---- Copy 单元格 Ctrl/Cmd+C ----
  document.addEventListener("keydown", function (ev) {
    if ((ev.ctrlKey || ev.metaKey) && ev.key === "c" && selectedCell) {
      ev.preventDefault();
      post({ op: "copy", text: selectedCell.text });
    }
  });

  // ---- 接收 Rust 消息（状态/复制提示） ----
  if (window.openidea && openidea.onMessage) {
    openidea.onMessage(function (text) {
      try {
        var msg = JSON.parse(text);
        if (msg.op === "status" && statusBar) statusBar.textContent = msg.text;
        if (msg.op === "toast" && msg.text) { statusBar.textContent = msg.text; setTimeout(function(){ statusBar.textContent = DATA.status; }, 3000); }
      } catch (e) {}
    });
  }

  // 初始渲染（从 boot 恢复过滤/仅同步/排序/勾选）
  if (statusBar) statusBar.textContent = DATA.status || "";
  if (filterInput && DATA.filter) filterInput.value = DATA.filter;
  if (syncedOnly) syncedOnly.checked = !!DATA.syncedOnly;
  renderHeader();
  render();
  if (filterInput) filterInput.focus();
  // 恢复已持久化的项目选择后刷新按钮标题
  updateProjectLabel();
  // 页面就绪：Rust 据此在后台任务里扫描（未扫描时刷新出数据帧）
  post({ op: "ready" });
})();
"#;

// ========================================================================
//  文档组装：把常量 CSS/JS 与 Rust 渲染的初始数据拼成完整 HTML body
// ========================================================================

/// 把 JSON 内嵌进 `<script>` 前做转义：JSON 字符串里的 `</` 会提前闭合 script 标签
/// （用户数据中可能出现 `</script>` 之类的原文），统一替换成合法的 `<\/`。
fn safe_script_json(json: &str) -> String {
    json.replace("</", "<\\/")
}

/// 组装工具窗口面板的 HTML body。
///
/// `boot_json` 是 Rust 渲染的初始数据（行/列/偏好/文案），以 `window.__MYHOPE__`
/// 注入；`labels` 用于渲染静态按钮/占位文案（与 boot 里的 labels 同源）。
/// `theme` 为 `light` / `dark`，决定状态底色与高亮配色。
pub fn panel_document(boot_json: &str, labels: &crate::views::i18n::Labels, theme: &str) -> String {
    format!(
        r#"<!doctype html>
<html data-theme="{theme}">
<head>
<meta charset="utf-8">
<style>
{css}
</style>
</head>
<body>
<div class="toolbar">
  <div class="popup-anchor" id="project-anchor">
    <button id="btn-projects">{project_all}</button>
    <div class="popup" id="project-pop"></div>
  </div>
  <button id="btn-refresh">{button_refresh}</button>
  <span class="spacer"></span>
  <button id="btn-sync">{button_sync_selected}</button>
  <button id="btn-check">{button_check_sync}</button>
  <button id="btn-export">{button_export}</button>
  <div class="popup-anchor" id="column-anchor">
    <button id="btn-columns">{button_columns}</button>
    <div class="popup" id="column-pop"></div>
  </div>
  <button id="btn-settings">{button_settings}</button>
</div>
<div class="filterbar">
  <span>{button_select_label}</span>
  <button id="btn-select-all">{button_select_all}</button>
  <button id="btn-invert">{button_invert}</button>
  <input type="text" id="filter" placeholder="{filter_placeholder}">
  <label><input type="checkbox" id="synced-only"> {filter_synced_only}</label>
</div>
<div class="tablewrap">
  <table class="grid">
    <thead><tr id="headrow"></tr></thead>
    <tbody id="tbody"></tbody>
  </table>
</div>
<div class="statusbar">
  <span id="status"></span>
  <span class="hint">{status_copy_hint}</span>
  <span class="spacer"></span>
  <span id="stats"></span>
  <span class="time" id="time"></span>
</div>
<div class="ctxmenu" id="ctxmenu"></div>
<script>
window.__MYHOPE__ = {boot};
{js}
</script>
</body>
</html>
"#,
        css = PANEL_CSS,
        theme = theme,
        boot = safe_script_json(boot_json),
        js = PANEL_JS,
        project_all = labels.project_all,
        button_refresh = labels.button_refresh,
        button_sync_selected = labels.button_sync_selected,
        button_check_sync = labels.button_check_sync,
        button_export = labels.button_export,
        button_columns = labels.button_columns,
        button_settings = labels.button_settings,
        button_select_label = labels.button_select_label,
        button_select_all = labels.button_select_all,
        button_invert = labels.button_invert,
        filter_placeholder = labels.filter_placeholder,
        filter_synced_only = labels.filter_synced_only,
        status_copy_hint = labels.status_copy_hint,
    )
}

/// 设置面板样式（复刻旧插件的分组表单布局：分组标题 + 标签列/控件列 + 注释行）。
pub const SETTINGS_CSS: &str = r#"
:root { color-scheme: light dark; }
* { box-sizing: border-box; }
html, body { margin: 0; padding: 0; height: 100%; }
body {
  font-family: var(--openidea-font-ui, system-ui, "Segoe UI", sans-serif);
  font-size: var(--openidea-font-size, 13px);
  color: var(--openidea-fg, #1f2328);
  background: var(--openidea-bg, #ffffff);
}
.pad { padding: 10px 16px 16px; }
.group { margin: 14px 0 4px; }
.group > .hdr {
  font-weight: 600; color: var(--openidea-fg, #1f2328);
  border-bottom: 1px solid var(--openidea-border, #dfe1e5);
  padding-bottom: 4px; margin-bottom: 8px;
}
.row { display: flex; align-items: center; gap: 10px; margin: 6px 0; }
.row > label.lbl {
  flex: 0 0 130px; text-align: right; color: var(--openidea-fg-muted, #57606a);
}
.row > .ctl { flex: 1 1 auto; display: flex; align-items: center; gap: 8px; min-width: 0; }
input[type="text"], input[type="password"], select {
  font: inherit; color: var(--openidea-fg, #1f2328);
  background: var(--openidea-bg-input, #ffffff);
  border: 1px solid var(--openidea-border, #d1d5da); border-radius: 4px;
  padding: 4px 8px; width: 100%; min-width: 0;
}
input[readonly] { background: var(--openidea-bg-elevated, #f6f7f8); }
select { max-width: 100%; }
button {
  font: inherit; color: var(--openidea-fg, #1f2328);
  background: var(--openidea-bg-elevated, #f6f7f8);
  border: 1px solid var(--openidea-border, #d1d5da);
  border-radius: 4px; padding: 4px 10px; cursor: pointer; white-space: nowrap;
}
button:hover { background: var(--openidea-bg-hover, #eef0f2); }
button.primary { background: var(--openidea-accent, #0969da); color: var(--openidea-fg-on-accent, #fff); border-color: transparent; }
button:disabled { opacity: .5; cursor: default; }
.comment { color: var(--openidea-fg-muted, #6e7781); font-size: 12px; margin: 2px 0 6px 140px; }
.inline-check { display: inline-flex; align-items: center; gap: 6px; }
.status { font-size: 12px; }
.status.ok { color: var(--openidea-success, #1a7f37); }
.status.err { color: var(--openidea-error, #cf222e); }
.status.busy { color: var(--openidea-fg-muted, #6e7781); }
.footer {
  position: sticky; bottom: 0; display: flex; justify-content: flex-end; gap: 8px;
  padding: 10px 16px; border-top: 1px solid var(--openidea-border, #dfe1e5);
  background: var(--openidea-bg, #ffffff);
}
.hidden { display: none !important; }
"#;

/// 设置面板脚本：读写表单、校验连接、加载/新建工作空间与分支。
pub const SETTINGS_JS: &str = r#"
(function () {
  const boot = window.__MYHOPE__ || {};
  const $ = (id) => document.getElementById(id);
  function post(msg) { if (window.openidea && openidea.postMessage) openidea.postMessage(JSON.stringify(msg)); }

  function tokenLabel() {
    const s = $("api-token").value.trim();
    if (s.length) return s;
    return $("api-token").dataset.stored === "1" ? boot.tokenStored : boot.tokenEmpty;
  }
  function toggleTokens() {
    const inp = $("api-token");
    inp.type = $("show-tokens").checked ? "text" : "password";
  }
  function applyVerifyState(kind, text) {
    const el = $("verify-status");
    el.className = "status " + (kind || "");
    el.textContent = text || "";
  }
  function collect() {
    const languageSel = $("language");
    const logSel = $("log-level");
    return {
      serverUrl: $("server-url").value.trim(),
      apiToken: $("api-token").value,
      language: languageSel.value,
      logLevel: logSel.value,
      workspaceId: $("workspace").value,
      branchId: $("branch").value,
      branchName: $("branch").selectedOptions[0] ? $("branch").selectedOptions[0].textContent : "",
      autoPublishPr: $("auto-publish-pr").checked,
      prTargetBranchId: $("pr-target-branch").value,
      createSubDirectory: $("sub-dir").checked,
      syncToGlobal: $("sync-to-global").checked
    };
  }
  function fillSelect(sel, items, keepValue) {
    const keep = keepValue || sel.value;
    sel.innerHTML = "";
    items.forEach((it) => {
      const o = document.createElement("option");
      o.value = it.id;
      o.textContent = it.name;
      sel.appendChild(o);
    });
    if (keep && items.some((it) => it.id === keep)) sel.value = keep;
  }

  $("show-tokens").addEventListener("change", toggleTokens);
  $("verify-btn").addEventListener("click", () => {
    const d = collect();
    if (!d.serverUrl) { applyVerifyState("err", boot.verifyEnterUrl); return; }
    if (!d.apiToken && $("api-token").dataset.stored !== "1") { applyVerifyState("err", boot.verifyEnterToken); return; }
    applyVerifyState("busy", boot.verifying);
    $("verify-btn").disabled = true;
    post({ op: "settings-verify", serverUrl: d.serverUrl, apiToken: d.apiToken, syncToGlobal: d.syncToGlobal });
  });
  $("apply-btn").addEventListener("click", () => { post({ op: "settings-save", ...collect() }); });
  $("cancel-btn").addEventListener("click", () => { post({ op: "settings-reload" }); });
  $("create-ws").addEventListener("click", () => {
    const name = prompt(boot.workspaceName);
    if (name && name.trim()) post({ op: "settings-create-workspace", name: name.trim() });
  });
  $("create-br").addEventListener("click", () => {
    const name = prompt(boot.branchName);
    if (name && name.trim()) post({ op: "settings-create-branch", name: name.trim() });
  });
  $("auto-publish-pr").addEventListener("change", () => {
    $("pr-target-branch").disabled = !$("auto-publish-pr").checked;
  });

  window.openidea.onMessage(function (raw) {
    let m; try { m = typeof raw === "string" ? JSON.parse(raw) : raw; } catch (e) { return; }
    if (!m || !m.op) return;
    if (m.op === "settings-state") {
      const s = m.state || {};
      $("server-url").value = s.serverUrl || "";
      $("api-token").value = "";
      $("api-token").type = "password";
      $("api-token").dataset.stored = s.hasToken ? "1" : "0";
      $("api-token").placeholder = s.hasToken ? boot.tokenStored : boot.tokenEmpty;
      $("instance-id").value = s.instanceId || "";
      $("language").value = s.language || "";
      $("log-level").value = s.logLevel || "";
      $("auto-publish-pr").checked = !!s.autoPublishPr;
      $("pr-target-branch").disabled = !s.autoPublishPr;
      $("sub-dir").checked = s.createSubDirectory !== false;
      if (typeof s.prTargetBranchId === "string") {
        const has = Array.from($("pr-target-branch").options).some((o) => o.value === s.prTargetBranchId);
        if (!has && s.prTargetBranchId) {
          const o = document.createElement("option");
          o.value = s.prTargetBranchId; o.textContent = s.prTargetBranchId;
          $("pr-target-branch").appendChild(o);
        }
        $("pr-target-branch").value = s.prTargetBranchId || "";
      }
    } else if (m.op === "settings-targets") {
      fillSelect($("workspace"), m.workspaces || [], m.workspaceId);
      fillSelect($("branch"), m.branches || [], m.branchId);
      fillSelect($("pr-target-branch"), m.branches || [], m.prTargetBranchId);
    } else if (m.op === "settings-verify-result") {
      $("verify-btn").disabled = false;
      applyVerifyState(m.ok ? "ok" : "err", m.text || "");
    } else if (m.op === "settings-saved") {
      applyVerifyState("ok", m.text || "");
    } else if (m.op === "settings-error") {
      $("verify-btn").disabled = false;
      applyVerifyState("err", m.text || "");
    }
  });

  post({ op: "settings-ready" });
})();
"#;

/// 组装设置面板的 HTML body。
pub fn settings_document(boot_json: &str, labels: &crate::views::i18n::Labels, theme: &str) -> String {
    format!(
        r#"<!doctype html>
<html data-theme="{theme}">
<head>
<meta charset="utf-8">
<style>
{css}
</style>
</head>
<body>
<div class="pad">
  <div class="group">
    <div class="hdr">{group_server}</div>
    <div class="row">
      <label class="lbl" for="server-url">{server_url}</label>
      <div class="ctl"><input type="text" id="server-url" autocomplete="off" spellcheck="false"></div>
    </div>
    <div class="row">
      <label class="lbl" for="api-token">{api_token}</label>
      <div class="ctl"><input type="password" id="api-token" autocomplete="off" spellcheck="false"></div>
    </div>
    <div class="row">
      <label class="lbl" for="instance-id">{instance_id}</label>
      <div class="ctl"><input type="text" id="instance-id" readonly></div>
    </div>
    <div class="row">
      <label class="lbl"></label>
      <div class="ctl"><label class="inline-check"><input type="checkbox" id="show-tokens"> {show_tokens}</label></div>
    </div>
    <div class="comment">{show_tokens_comment}</div>
    <div class="row">
      <label class="lbl"></label>
      <div class="ctl">
        <label class="inline-check"><input type="checkbox" id="sync-to-global"> {sync_to_global}</label>
        <button id="verify-btn">{verify}</button>
        <span id="verify-status" class="status"></span>
      </div>
    </div>
    <div class="comment">{sync_to_global_comment}</div>
  </div>

  <div class="group">
    <div class="hdr">{group_target}</div>
    <div class="row">
      <label class="lbl" for="workspace">{workspace}</label>
      <div class="ctl"><select id="workspace"></select><button id="create-ws">{create_workspace}</button></div>
    </div>
    <div class="row">
      <label class="lbl" for="branch">{branch}</label>
      <div class="ctl"><select id="branch"></select><button id="create-br">{create_branch}</button></div>
    </div>
    <div class="comment">{target_comment}</div>
  </div>

  <div class="group">
    <div class="hdr">{group_pr}</div>
    <div class="row">
      <label class="lbl"></label>
      <div class="ctl"><label class="inline-check"><input type="checkbox" id="auto-publish-pr"> {auto_publish_pr}</label></div>
    </div>
    <div class="comment">{auto_publish_pr_comment}</div>
    <div class="row">
      <label class="lbl" for="pr-target-branch">{pr_target_branch}</label>
      <div class="ctl"><select id="pr-target-branch" disabled></select></div>
    </div>
    <div class="comment">{pr_comment}</div>
  </div>

  <div class="group">
    <div class="hdr">{group_language}</div>
    <div class="row">
      <label class="lbl" for="language">{language}</label>
      <div class="ctl"><select id="language">
        <option value="">{use_global_default}</option>
        <option value="en">English</option>
        <option value="zh">中文</option>
      </select></div>
    </div>
    <div class="comment">{language_comment}</div>
  </div>

  <div class="group">
    <div class="hdr">{group_logging}</div>
    <div class="row">
      <label class="lbl" for="log-level">{log_level}</label>
      <div class="ctl"><select id="log-level">
        <option value="">{use_global_default}</option>
        <option value="DEBUG">DEBUG</option>
        <option value="INFO">INFO</option>
        <option value="WARN">WARN</option>
        <option value="ERROR">ERROR</option>
      </select></div>
    </div>
    <div class="comment">{logging_comment}</div>
    <div class="row">
      <label class="lbl"></label>
      <div class="ctl"><label class="inline-check"><input type="checkbox" id="sub-dir"> {subdir}</label></div>
    </div>
    <div class="comment">{subdir_comment}</div>
  </div>

  <div class="group">
    <div class="hdr">{group_note}</div>
    <div class="comment" style="margin-left:0">{note}</div>
  </div>
</div>
<div class="footer">
  <button id="apply-btn" class="primary">{apply}</button>
  <button id="cancel-btn">{cancel}</button>
</div>
<script>
window.__MYHOPE__ = {boot};
{js}
</script>
</body>
</html>
"#,
        css = SETTINGS_CSS,
        theme = theme,
        boot = safe_script_json(boot_json),
        js = SETTINGS_JS,
        group_server = labels.settings_group_server,
        server_url = labels.settings_server_url,
        api_token = labels.settings_api_token,
        instance_id = labels.settings_instance_id,
        show_tokens = labels.settings_show_tokens,
        show_tokens_comment = labels.settings_show_tokens_comment,
        sync_to_global = labels.settings_sync_to_global,
        verify = labels.settings_verify,
        sync_to_global_comment = labels.settings_sync_to_global_comment,
        group_target = labels.settings_group_target,
        workspace = labels.settings_workspace,
        branch = labels.settings_branch,
        create_workspace = labels.settings_create_workspace,
        create_branch = labels.settings_create_branch,
        target_comment = labels.settings_target_comment,
        group_pr = labels.settings_group_pr,
        auto_publish_pr = labels.settings_auto_publish_pr,
        auto_publish_pr_comment = labels.settings_auto_publish_pr_comment,
        pr_target_branch = labels.settings_pr_target_branch,
        pr_comment = labels.settings_pr_comment,
        group_language = labels.settings_group_language,
        language = labels.settings_language,
        language_comment = labels.settings_language_comment,
        use_global_default = labels.settings_use_global_default,
        group_logging = labels.settings_group_logging,
        log_level = labels.settings_log_level,
        logging_comment = labels.settings_logging_comment,
        subdir = labels.settings_subdir,
        subdir_comment = labels.settings_subdir_comment,
        group_note = labels.settings_group_note,
        note = labels.settings_note,
        apply = labels.settings_apply,
        cancel = labels.settings_cancel,
    )
}
