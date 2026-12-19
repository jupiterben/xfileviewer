import ImageViewer from "../ui/ImageViewer";
import { mountUi } from "../ui/mount";
import type { Viewer, ViewerContext, ViewerHandle } from "../core/types";

export function imageViewer(id: string, extensions: string[]): Viewer {
  return {
    id,
    kindId: "image",
    extensions,
    mount(el, ctx) {
      return mountImage(el, ctx);
    },
  };
}

function mountImage(el: HTMLElement, ctx: ViewerContext): ViewerHandle {
  const view = mountUi(ImageViewer, { target: el, props: { ctx } });
  return { destroy() { view.dispose(); } };
}
