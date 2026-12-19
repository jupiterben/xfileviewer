import { createEffect, createMemo, createSignal } from "solid-js";
import { For, Show } from "solid-js/web";
import { message } from "@tauri-apps/plugin-dialog";
import { basename, dirname } from "../core/path";
import { ChevronDown, ChevronRight, File, Folder, FolderOpen, ListCollapse } from "lucide-solid";
import {
  buildFileTree, fileAncestors, filePathKey, visibleFileRows,
  type FileNode, type FileRow, type SidebarFolders,
} from "./fileTree";
import {
  chooseOtherApplication, listOpenWithApps, openFileWith, type OpenWithApp,
} from "../shell/openWith";

export type SidebarHandle = {
  update: (nextItems: string[], nextIndex: number, nextFolders?: SidebarFolders) => void;
};

export type SidebarProps = {
  onSelect: (index: number) => void;
  onLoadDirectory?: (path: string) => void;
  bindHandle?: (handle: SidebarHandle) => void;
};

export default function Sidebar(props: SidebarProps) {
  const onLoadDirectory = props.onLoadDirectory ?? (() => {});

  const [folders, setFolders] = createSignal<SidebarFolders>({
    root: "", directories: [], loaded: [], loading: [], errors: {},
  });
  const [expanded, setExpanded] = createSignal(new Set<string>());
  const [focused, setFocused] = createSignal<string | null>(null);
  const [treeRoot, setTreeRoot] = createSignal("");
  const [treeDirectories, setTreeDirectories] = createSignal<string[]>([]);
  let lastItems: string[] | null = null;

  const [items, setItems] = createSignal<string[]>([]);
  const [index, setIndex] = createSignal(-1);
  const [filesOpen, setFilesOpen] = createSignal(localStorage.getItem("sidebar-files-open") !== "0");
  const [appsOpen, setAppsOpen] = createSignal(localStorage.getItem("sidebar-apps-open") !== "0");
  const [apps, setApps] = createSignal<OpenWithApp[]>([]);
  const [appsLoading, setAppsLoading] = createSignal(false);
  const [appsError, setAppsError] = createSignal("");
  const [launchingId, setLaunchingId] = createSignal<string | null>(null);
  let listEl: HTMLElement | undefined;

  const currentPath = createMemo(() => index() >= 0 ? (items()[index()] ?? null) : null);
  const tree = createMemo(() => buildFileTree(treeRoot(), items(), treeDirectories()));
  const loadingSet = createMemo(() => new Set(folders().loading));
  const loadedSet = createMemo(() => new Set(folders().loaded));
  const rows = createMemo(() => visibleFileRows(tree(), expanded()));
  const focusId = createMemo(() => rows().some(row => row.node.id === focused()) ? focused()
    : rows().find(row => row.node.index === index() && row.node.kind === "file")?.node.id ?? rows()[0]?.node.id);
  const visibleCount = createMemo(() => rows().filter(row => row.node.kind === "file").length);
  const activeAncestors = createMemo(() => new Set(
    fileAncestors(folders().root, currentPath() ?? "").map(filePathKey),
  ));

  props.bindHandle?.({
    update(nextItems, nextIndex, nextFolders) {
      const previousPath = currentPath();
      const state = nextFolders ?? {
        root: nextItems[0] ? dirname(nextItems[0]) : "", directories: [], loaded: [], loading: [], errors: {},
      };
      if (state.session !== folders().session || filePathKey(state.root) !== filePathKey(folders().root)) {
        setExpanded(new Set<string>());
        setFocused(null);
      }
      if (nextItems !== lastItems || nextItems.length !== items().length) setItems([...nextItems]);
      lastItems = nextItems;
      setTreeRoot(state.root);
      if (state.directories.length !== treeDirectories().length
        || state.directories.some((path, at) => path !== treeDirectories()[at])) {
        setTreeDirectories([...state.directories]);
      }
      setIndex(nextIndex);
      setFolders(state);
      const path = nextItems[nextIndex];
      if (path && path !== previousPath) {
        setExpanded(prev => new Set([...prev, ...fileAncestors(state.root, path).map(filePathKey)]));
        setFocused(filePathKey(path));
      }
    },
  });

  function toggleFolder(node: FileNode) {
    const next = new Set(expanded());
    if (next.has(node.id)) next.delete(node.id);
    else {
      next.add(node.id);
      onLoadDirectory(node.path);
    }
    setExpanded(next);
    setFocused(node.id);
  }

  function focusRow(id: string) {
    setFocused(id);
    queueMicrotask(() => listEl?.querySelector<HTMLElement>('[tabindex="0"]')?.focus());
  }

  function treeKeydown(event: KeyboardEvent, row: FileRow) {
    const list = rows();
    const at = list.findIndex(item => item.node.id === row.node.id);
    let target: string | undefined;
    switch (event.key) {
      case "ArrowDown": target = list[Math.min(at + 1, list.length - 1)]?.node.id; break;
      case "ArrowUp": target = list[Math.max(at - 1, 0)]?.node.id; break;
      case "Home": target = list[0]?.node.id; break;
      case "End": target = list[list.length - 1]?.node.id; break;
      case "ArrowRight":
        if (row.node.kind === "directory") {
          if (!expanded().has(row.node.id)) toggleFolder(row.node);
          else target = row.node.children[0]?.id;
        }
        break;
      case "ArrowLeft":
        if (row.node.kind === "directory" && expanded().has(row.node.id)) toggleFolder(row.node);
        else target = row.parent;
        break;
      default: return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (target) focusRow(target);
  }

  function toggleFiles() {
    const next = !filesOpen();
    setFilesOpen(next);
    localStorage.setItem("sidebar-files-open", next ? "1" : "0");
  }

  function toggleApps() {
    const next = !appsOpen();
    setAppsOpen(next);
    localStorage.setItem("sidebar-apps-open", next ? "1" : "0");
  }

  let appsRequest = 0;
  createEffect(() => {
    const path = currentPath();
    const request = ++appsRequest;
    setAppsError("");
    if (!path) {
      setApps([]);
      setAppsLoading(false);
      return;
    }
    setAppsLoading(true);
    listOpenWithApps(path)
      .then(result => {
        if (request !== appsRequest) return;
        setApps(result);
        setAppsLoading(false);
      })
      .catch(error => {
        if (request !== appsRequest) return;
        setApps([]);
        setAppsError(String(error));
        setAppsLoading(false);
      });
  });

  createEffect(() => {
    void currentPath();
    if (!filesOpen() || !listEl) return;
    const active = listEl.querySelector(".sidebar-file.active");
    if (active && typeof active.scrollIntoView === "function") {
      active.scrollIntoView({ block: "nearest" });
    }
  });

  async function launch(app: OpenWithApp) {
    const path = currentPath();
    if (!path || launchingId()) return;
    setLaunchingId(app.id);
    try {
      await openFileWith(path, app.id);
    } catch (error) {
      await message(String(error), { title: "无法打开文件", kind: "error" });
    } finally {
      setLaunchingId(null);
    }
  }

  async function chooseOther() {
    const path = currentPath();
    if (!path) return;
    try {
      await chooseOtherApplication(path);
    } catch (error) {
      await message(String(error), { title: "无法打开程序选择器", kind: "error" });
    }
  }

  return (
    <>
      <section class="sidebar-section" classList={{ "is-open": filesOpen() }}>
        <div class="sidebar-file-heading">
          <button type="button" class="sidebar-header" onClick={toggleFiles} aria-expanded={filesOpen()} aria-controls="sidebar-file-tree">
            <span class="sidebar-chevron" aria-hidden="true">{filesOpen() ? "▾" : "▸"}</span>
            <span class="sidebar-title">文件列表</span>
            <span class="sidebar-count" title="已加载的同类文件">{items().length}</span>
          </button>
          <button
            type="button"
            class="sidebar-tool"
            title="收起所有子目录"
            aria-label="收起所有子目录"
            disabled={!filesOpen() || expanded().size === 0}
            onClick={() => { setExpanded(new Set<string>()); setFocused(null); }}
          >
            <ListCollapse size={15} stroke-width={1.7} />
          </button>
        </div>
        <Show when={filesOpen()}>
          <div class="sidebar-root" title={folders().root}>
            <Folder size={14} stroke-width={1.7} />
            <span>{basename(folders().root) || folders().root || "当前目录"}</span>
          </div>
          <div
            id="sidebar-file-tree"
            class="sidebar-files"
            role="tree"
            aria-label="当前目录的文件与子目录"
            ref={el => { listEl = el; }}
          >
            <For
              each={rows()}
              fallback={<p class="sidebar-empty">没有文件</p>}
            >
              {row => {
                const node = () => row.node;
                const isFolder = () => node().kind === "directory";
                const isExpanded = () => isFolder() && expanded().has(node().id);
                const loading = () => isFolder() && loadingSet().has(node().id);
                const loaded = () => isFolder() && loadedSet().has(node().id);
                const error = () => folders().errors[node().id];
                return (
                  <div class="sidebar-tree-entry" style={{ display: "contents" }}>
                    <button
                      type="button"
                      role="treeitem"
                      class="sidebar-tree-row"
                      classList={{
                        "sidebar-file": !isFolder(),
                        "sidebar-folder": isFolder(),
                        active: !isFolder() && node().index === index(),
                        "contains-current": isFolder() && activeAncestors().has(node().id),
                      }}
                      style={{ "--level": `${row.level - 1}` }}
                      aria-level={row.level}
                      aria-posinset={row.position}
                      aria-setsize={row.size}
                      aria-expanded={isFolder() ? isExpanded() : undefined}
                      aria-selected={isFolder() ? undefined : node().index === index()}
                      aria-busy={isFolder() ? loading() : undefined}
                      aria-describedby={isExpanded() && (error() || loading() || (loaded() && node().children.length === 0))
                        ? `folder-status-${encodeURIComponent(node().id)}`
                        : undefined}
                      tabIndex={focusId() === node().id ? 0 : -1}
                      title={error() ? `${node().path}\n${error()}\n收起后再次展开可重试` : node().path}
                      onFocus={() => { setFocused(node().id); }}
                      onKeyDown={event => treeKeydown(event, row)}
                      onClick={() => { if (isFolder()) toggleFolder(node()); else props.onSelect(node().index); }}
                    >
                      <span class="sidebar-row-chevron" aria-hidden="true">
                        {isFolder() && (isExpanded() ? <ChevronDown size={13} /> : <ChevronRight size={13} />)}
                      </span>
                      <span class="sidebar-row-icon" aria-hidden="true">
                        {isFolder()
                          ? (isExpanded() ? <FolderOpen size={15} stroke-width={1.6} /> : <Folder size={15} stroke-width={1.6} />)
                          : <File size={14} stroke-width={1.6} />}
                      </span>
                      <span class="sidebar-file-name">{node().label}</span>
                      {isFolder() && (
                        <span class="sidebar-folder-count" title="已加载的同类文件数">
                          {loading() ? "…" : error() ? "!" : loaded() ? node().count : ""}
                        </span>
                      )}
                    </button>
                    <Show when={isExpanded() && (error() || loading() || (loaded() && node().children.length === 0))}>
                      <p
                        id={`folder-status-${encodeURIComponent(node().id)}`}
                        role="status"
                        aria-live="polite"
                        class="sidebar-folder-status"
                        classList={{ "sidebar-error": !!error() }}
                        style={{ "--level": row.level }}
                      >
                        {error() ? "读取失败，收起后展开可重试" : loading() ? "正在读取…" : "没有同类文件"}
                      </p>
                    </Show>
                  </div>
                );
              }}
            </For>
          </div>
          <div class="sidebar-summary">
            已显示 {visibleCount()} / {items().length} 个同类文件
            <span>点击目录展开 / 收起</span>
          </div>
        </Show>
      </section>

      <section class="sidebar-section sidebar-section-apps" classList={{ "is-open": appsOpen() }}>
        <button type="button" class="sidebar-header" onClick={toggleApps} aria-expanded={appsOpen()}>
          <span class="sidebar-chevron">{appsOpen() ? "▾" : "▸"}</span>
          <span class="sidebar-title">打开方式</span>
        </button>
        <Show when={appsOpen()}>
          <div class="sidebar-apps">
            <Show when={appsLoading()} fallback={(
              <Show when={appsError()} fallback={(
                <>
                  <For each={apps()} fallback={<p class="sidebar-empty">未找到关联程序</p>}>
                    {app => (
                      <button
                        type="button"
                        class="sidebar-app"
                        disabled={!currentPath() || launchingId() !== null}
                        title={`${app.name}\n${app.id}`}
                        onClick={() => { void launch(app); }}
                      >
                        {app.icon
                          ? <img class="sidebar-app-icon" src={app.icon} alt="" draggable={false} />
                          : (
                            <span class="sidebar-app-icon sidebar-app-icon-fallback" aria-hidden="true">
                              {app.name.slice(0, 1).toUpperCase()}
                            </span>
                          )}
                        <span class="sidebar-app-name">
                          {launchingId() === app.id ? `正在打开… ${app.name}` : app.name}
                        </span>
                      </button>
                    )}
                  </For>
                  <button type="button" class="sidebar-app sidebar-app-other" disabled={!currentPath()} onClick={() => { void chooseOther(); }}>
                    <span class="sidebar-app-icon sidebar-app-icon-fallback" aria-hidden="true">⋯</span>
                    <span class="sidebar-app-name">使用其他程序…</span>
                  </button>
                </>
              )}>
                <p class="sidebar-empty sidebar-error" title={appsError()}>{appsError()}</p>
              </Show>
            )}>
              <p class="sidebar-empty">正在查询…</p>
            </Show>
          </div>
        </Show>
      </section>
    </>
  );
}