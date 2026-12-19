export type ModelViewerProps = {
  name: string;
  path: string;
  onOpen?: () => void;
  onReset: () => void;
  onRotate: (checked: boolean) => void;
  onWireframe: (checked: boolean) => void;
};

export default function ModelViewer(props: ModelViewerProps) {
  return (
    <div class="model-viewer">
      <div class="model-toolbar">
        {props.onOpen && (
          <button type="button" title="打开模型 (Ctrl/Cmd+O)" onClick={props.onOpen}>打开</button>
        )}
        <span class="model-file-name" title={props.path}>{props.name}</span>
        <button type="button" onClick={props.onReset}>重置视角</button>
        <label>
          <input type="checkbox" onChange={event => props.onRotate(event.currentTarget.checked)} />
          自动旋转
        </label>
        <label>
          <input class="model-wireframe" type="checkbox" onChange={event => props.onWireframe(event.currentTarget.checked)} />
          线框
        </label>
      </div>
      <div class="model-main">
        <div class="model-viewport" data-no-window-drag>
          <div class="model-loading">正在加载模型…</div>
        </div>
      </div>
      <span class="model-status" role="status">正在加载模型…</span>
    </div>
  );
}