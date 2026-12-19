export default function VideoOverlay() {
  return (
    <div class="video-overlay-layer">
      <div class="video-overlay-pop">
        <div class="video-volume-rail">
          <div class="video-volume-track" aria-hidden="true">
            <div class="video-volume-fill" />
            <div class="video-volume-thumb" />
          </div>
          <input type="range" class="video-overlay-volume" min="0" max="100" step="1" value="100" aria-label="音量" />
        </div>
        <span class="video-volume-value" aria-hidden="true" />
      </div>
    </div>
  );
}