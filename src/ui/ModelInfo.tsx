import { createEffect, createMemo, createSignal, Show } from "solid-js";
import { For } from "solid-js/web";
import type { FbxDetails } from "../plugins/model/fbx/details";
import Tree from "./Tree";
import { flushSync } from "./mount";
import { valueTree } from "./tree";

export type ModelInfoHandle = {
  update: (next: Array<[string, string | number]>, sdk?: FbxDetails) => void;
};

export type ModelInfoProps = {
  bindHandle?: (handle: ModelInfoHandle) => void;
};

function Statistics(props: { rows: Array<[string, string | number]> }) {
  return (
    <table>
      <tbody>
        <For each={props.rows}>
          {([label, value]) => (
            <tr>
              <th scope="row">{label}</th>
              <td>{typeof value === "number" ? value.toLocaleString() : value}</td>
            </tr>
          )}
        </For>
      </tbody>
    </table>
  );
}

export default function ModelInfo(props: ModelInfoProps) {
  const [rows, setRows] = createSignal<Array<[string, string | number]>>([]);
  const [collapsed, setCollapsed] = createSignal(false);
  const [details, setDetails] = createSignal<FbxDetails | undefined>();
  let panelEl: HTMLElement | undefined;
  createEffect(() => {
    if (panelEl) panelEl.hidden = collapsed();
  });

  props.bindHandle?.({
    update(next, sdk) {
      setRows(next);
      setDetails(sdk);
    },
  });

  const nodes = createMemo(() => {
    const d = details();
    if (!d) return [];
    const scene = valueTree("scene", d.scene, "scene");
    const children = scene.children!;
    const first = ["rootNode", "globalSettings", "materials", "textures", "animStacks", "poses", "cameras", "lights", "videos", "connections"];
    scene.children = () => children().slice().sort((a, b) => {
      const rank = (label: string) => first.includes(label) ? first.indexOf(label) : first.length;
      return rank(a.label) - rank(b.label);
    });
    return [scene, valueTree("document", d.document, "document")];
  });

  return (
    <>
      <button
        type="button"
        class="model-info-toggle"
        title={collapsed() ? "展开模型信息" : "收起模型信息"}
        aria-label={collapsed() ? "展开模型信息" : "收起模型信息"}
        aria-expanded={!collapsed()}
        onClick={() => flushSync(() => {
          setCollapsed(value => {
            const next = !value;
            if (panelEl) panelEl.hidden = next;
            return next;
          });
        })}
      >
        {collapsed() ? "‹" : "›"}
      </button>
      <aside ref={el => { panelEl = el; }} class="model-info" classList={{ "model-info-sdk": !!details() }} data-no-window-drag>
        <Show
          when={details()}
          fallback={(
            <>
              <h2>模型信息</h2>
              <Statistics rows={rows()} />
            </>
          )}
        >
          {d => (
            <>
              <details class="model-summary" open>
                <summary>模型信息</summary>
                <Statistics rows={rows()} />
              </details>
              <section class="model-sdk">
                <h2>FBX SDK 详情</h2>
                <p class="model-sdk-meta">@infloopgame/lib-fbx · {d().document.format} · {d().document.version}</p>
                <Show when={details()} keyed>
                  <Tree nodes={nodes()} label="FBX SDK 详情" initialExpanded={["scene"]} />
                </Show>
              </section>
            </>
          )}
        </Show>
      </aside>
    </>
  );
}