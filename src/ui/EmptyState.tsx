import { createSignal } from "solid-js";
import FolderOpen from "lucide-solid/icons/folder-open";
import Images from "lucide-solid/icons/images";
import Settings from "lucide-solid/icons/settings";

export type EmptyStateProps = {
  message: string;
  version?: string;
  onOpen: () => void | Promise<void>;
  onSettings?: () => void;
};

export default function EmptyState(props: EmptyStateProps) {
  const [opening, setOpening] = createSignal(false);

  async function open() {
    if (opening()) return;
    setOpening(true);
    try {
      await props.onOpen();
    } finally {
      setOpening(false);
    }
  }

  return (
    <div class="empty-wrap">
      <div class="empty-content">
        <div class="empty-icon" aria-hidden="true">
          <Images size={40} stroke-width={1.5} />
        </div>
        <p class="empty">{props.message}</p>
        <div class="empty-actions" data-no-window-drag>
          <button type="button" class="empty-open" onClick={open} disabled={opening()} aria-busy={opening()}>
            <FolderOpen size={16} aria-hidden="true" />
            <span>打开</span>
          </button>
          {props.onSettings && (
            <button type="button" class="empty-settings" onClick={props.onSettings} disabled={opening()}>
              <Settings size={16} aria-hidden="true" />
              <span>设置</span>
            </button>
          )}
        </div>
        {props.version && <p class="app-version">{props.version}</p>}
      </div>
    </div>
  );
}