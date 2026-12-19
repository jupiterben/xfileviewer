import { createMemo, createSignal } from "solid-js";
import { For } from "solid-js/web";
import { ChevronDown, ChevronRight } from "lucide-solid";
import { flushSync } from "./mount";
import { visibleTreeRows, type TreeNode, type TreeRow } from "./tree";

export type TreeProps = {
  nodes: TreeNode[];
  label: string;
  initialExpanded?: string[];
};

export default function Tree(props: TreeProps) {
  const [expanded, setExpanded] = createSignal(new Set(props.initialExpanded ?? []));
  const [active, setActive] = createSignal("");
  let tree!: HTMLDivElement;
  const rows = createMemo(() => visibleTreeRows(props.nodes, expanded()));
  const activeId = createMemo(() => rows().some(row => row.node.id === active())
    ? active()
    : rows()[0]?.node.id);

  function toggle(node: TreeNode, open = !expanded().has(node.id)) {
    if (!node.children) return;
    const next = new Set(expanded());
    if (open) next.add(node.id);
    else next.delete(node.id);
    setExpanded(next);
  }

  function focus(id: string) {
    flushSync(() => { setActive(id); });
    tree.querySelector<HTMLElement>('[tabindex="0"]')?.focus();
  }

  function keydown(event: KeyboardEvent, row: TreeRow, index: number) {
    let target: string | undefined;
    const list = rows();
    switch (event.key) {
      case "ArrowDown": target = list[index + 1]?.node.id; break;
      case "ArrowUp": target = list[index - 1]?.node.id; break;
      case "Home": target = list[0]?.node.id; break;
      case "End": target = list[list.length - 1]?.node.id; break;
      case "ArrowRight":
        if (row.node.children && !expanded().has(row.node.id)) toggle(row.node, true);
        else if (row.node.children) target = list[index + 1]?.node.id;
        break;
      case "ArrowLeft":
        if (expanded().has(row.node.id)) toggle(row.node, false);
        else target = row.parent;
        break;
      case "Enter":
      case " ": toggle(row.node); break;
      default: return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (target) focus(target);
  }

  return (
    <div class="sdk-tree" role="tree" aria-label={props.label} ref={tree}>
      <For each={rows()}>
        {(row, index) => (
          <div
            class="sdk-tree-row"
            role="treeitem"
            aria-level={row.level}
            aria-posinset={row.position}
            aria-setsize={row.size}
            aria-selected={activeId() === row.node.id}
            aria-expanded={row.node.children ? expanded().has(row.node.id) : undefined}
            tabIndex={activeId() === row.node.id ? 0 : -1}
            style={{ "padding-left": `${6 + Math.min(row.level - 1, 8) * 12}px` }}
            onFocus={() => { setActive(row.node.id); }}
            onClick={() => { focus(row.node.id); toggle(row.node); }}
            onKeyDown={event => keydown(event, row, index())}
          >
            <span class="sdk-tree-chevron" aria-hidden="true">
              {row.node.children && (
                expanded().has(row.node.id) ? <ChevronDown size={14} /> : <ChevronRight size={14} />
              )}
            </span>
            <span class="sdk-tree-content">
              <span class="sdk-tree-label">{row.node.label}</span>
              <span class="sdk-tree-value">{row.node.value}</span>
            </span>
          </div>
        )}
      </For>
    </div>
  );
}