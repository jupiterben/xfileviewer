import { batch } from "solid-js";
import { render } from "solid-js/web";
import type { JSX } from "solid-js";

/** Mirrors Svelte `flushSync` enough for tests and settings UI updates. */
export function flushSync(work?: () => void) {
  batch(() => { work?.(); });
}

type MountOptions<P> = {
  target: HTMLElement;
  props?: P;
};

export function mountUi<P extends Record<string, unknown>>(
  Component: (props: P) => JSX.Element,
  options: MountOptions<P>,
) {
  const dispose = render(() => Component(options.props ?? ({} as P)), options.target);
  return { dispose: () => dispose() };
}

type ImperativeOptions<P, H> = MountOptions<P> & {
  Component: (props: P & { bindHandle: (handle: H) => void }) => JSX.Element;
};

export function mountImperative<P extends Record<string, unknown>, H extends Record<string, unknown>>(
  options: ImperativeOptions<P, H>,
): { dispose: () => void } & H {
  let handle: H | undefined;
  const dispose = render(
    () => options.Component({ ...(options.props ?? ({} as P)), bindHandle: (next) => { handle = next; } }),
    options.target,
  );
  return new Proxy({ dispose: () => dispose() } as { dispose: () => void } & H, {
    get(target, prop, receiver) {
      if (prop === "dispose") return target.dispose;
      const fn = handle?.[prop as keyof H];
      if (typeof fn === "function") return fn.bind(handle);
      return Reflect.get(target, prop, receiver);
    },
  });
}