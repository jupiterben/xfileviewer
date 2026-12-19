import { createSignal, onMount } from "solid-js";
import type { ViewerContext } from "../core/types";

export default function ImageViewer(props: { ctx: ViewerContext }) {
  const [pending, setPending] = createSignal(true);
  let imgEl: HTMLImageElement | undefined;
  let reported = false;

  onMount(() => {
    if (imgEl?.complete && imgEl.naturalWidth > 0) void reveal(imgEl);
  });

  function reportLoaded(event: Event) {
    void reveal(event.currentTarget as HTMLImageElement);
  }

  async function reveal(img: HTMLImageElement) {
    const width = img.naturalWidth;
    const height = img.naturalHeight;
    if (reported || width <= 0 || height <= 0) return;
    reported = true;
    await props.ctx.onContentSize?.(width, height);
    await new Promise<void>((resolve) => {
      requestAnimationFrame(() => resolve());
    });
    void img.offsetWidth;
    setPending(false);
  }

  return (
    <img
      ref={el => { imgEl = el; }}
      class="media image"
      classList={{ "image-pending": pending() }}
      alt={props.ctx.path}
      src={props.ctx.src}
      onLoad={reportLoaded}
      onError={() => props.ctx.onError("无法加载图片：文件不可读或编码不受支持")}
    />
  );
}