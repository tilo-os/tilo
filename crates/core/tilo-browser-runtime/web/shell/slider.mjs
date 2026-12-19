// A range keeps its live thumb position while a workspace reply can
// replace its style with an older fill. Read the browser's stepped and
// clamped value after both input and attribute changes.
export function syncSlider(input) {
  if (input.type !== 'range') return;
  const min = Number(input.min) || 0;
  const max = input.max === '' ? 100 : Number(input.max);
  const share = max > min ? (input.valueAsNumber - min) / (max - min) : 0;
  const property = input.classList.contains('tilo-slider') ? '--tilo-slider-pct' : '--w-pct';
  const fill = (share * 100).toFixed(3) + '%';
  if (input.style.getPropertyValue(property) !== fill) input.style.setProperty(property, fill);
}
