import { createSignal } from "solid-js";
import { For } from "solid-js/web";
import { MARKDOWN_THEMES, type MarkdownTheme } from "../plugins/markdown/themes";
import { MARKDOWN_WIDTHS, type MarkdownWidth } from "../plugins/markdown/widths";

export type MarkdownChoicesHandle = {
  update: (index: number, themeId: string, widthId: string) => void;
};

export type MarkdownChoicesProps = {
  onTheme: (theme: MarkdownTheme) => void;
  onWidth: (width: MarkdownWidth) => void;
  bindHandle?: (handle: MarkdownChoicesHandle) => void;
};

export default function MarkdownChoices(props: MarkdownChoicesProps) {
  const [selected, setSelected] = createSignal(0);
  const [theme, setTheme] = createSignal("");
  const [width, setWidth] = createSignal("");

  props.bindHandle?.({
    update(index, themeId, widthId) {
      setSelected(index);
      setTheme(themeId);
      setWidth(widthId);
    },
  });

  return (
    <>
      <div class="md-theme-picker-label">主题</div>
      <For each={MARKDOWN_THEMES}>
        {(item, index) => (
          <button
            type="button"
            role="option"
            aria-selected={index() === selected()}
            data-current={item.id === theme() ? "true" : undefined}
            onClick={() => props.onTheme(item)}
          >
            {item.label}
          </button>
        )}
      </For>
      <div class="md-theme-picker-label">宽度</div>
      <For each={MARKDOWN_WIDTHS}>
        {(item, index) => (
          <button
            type="button"
            role="option"
            aria-selected={MARKDOWN_THEMES.length + index() === selected()}
            data-current={item.id === width() ? "true" : undefined}
            onClick={() => props.onWidth(item)}
          >
            {item.label}
          </button>
        )}
      </For>
    </>
  );
}