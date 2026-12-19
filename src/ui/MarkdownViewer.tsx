export default function MarkdownViewer() {
  return (
    <>
      <div class="markdown-body" />
      <button type="button" class="md-theme-toggle" aria-label="Markdown 主题与宽度" />
      <div class="md-theme-picker" role="listbox" aria-label="Markdown 主题与宽度" tabIndex={-1} hidden />
    </>
  );
}