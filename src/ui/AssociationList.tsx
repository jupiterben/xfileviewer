import { createSignal } from "solid-js";
import { For } from "solid-js/web";
import type { AssociationRow } from "../shell/associationSettings";
import { groupAssociationRows } from "../shell/associationSettings";

export type AssociationListHandle = {
  update: (next: AssociationRow[], busy: boolean) => void;
};

export type AssociationListProps = {
  onKind: (kind: string, checked: boolean) => void;
  onRow: (ext: string, checked: boolean) => void;
  bindHandle?: (handle: AssociationListHandle) => void;
};

export default function AssociationList(props: AssociationListProps) {
  const [rows, setRows] = createSignal<AssociationRow[]>([]);
  const [applying, setApplying] = createSignal(false);

  props.bindHandle?.({
    update(next, busy) {
      setRows(next);
      setApplying(busy);
    },
  });

  return (
    <For each={groupAssociationRows(rows())}>
      {group => (
        <div class="assoc-group" style={{ display: "contents" }}>
          <label class="assoc-kind">
            <input
              type="checkbox"
              checked={group.checkState === "all"}
              ref={el => { el.indeterminate = group.checkState === "mixed"; }}
              disabled={applying()}
              onChange={event => props.onKind(group.kindId, event.currentTarget.checked)}
            />
            <span>{group.label}</span>
          </label>
          <div class="assoc-exts">
            <For each={group.rows}>
              {row => (
                <label class="assoc-row" classList={{ "is-error": !!row.error }} title={row.error || row.pluginName}>
                  <input
                    type="checkbox"
                    checked={row.granted}
                    disabled={applying()}
                    onChange={event => props.onRow(row.ext, event.currentTarget.checked)}
                  />
                  <span class="assoc-ext">.{row.ext}</span>
                </label>
              )}
            </For>
          </div>
        </div>
      )}
    </For>
  );
}