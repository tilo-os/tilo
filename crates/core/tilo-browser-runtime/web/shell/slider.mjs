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

// The renderer supplies units and rounding. Only its own readout belongs
// to this slider, even if a different numeric label follows the control.
export function sliderSnapshot(input) {
  return {value:input._tiloAppVal ?? input.defaultValue, words:input.getAttribute('aria-valuetext')};
}

export function paintSlider(input, snapshot) {
  input.value = snapshot.value;
  syncSlider(input);
  if (snapshot.words == null) return;
  input.setAttribute('aria-valuetext', snapshot.words);
  const row = input.closest('.w-slider');
  if (row?.querySelector('.w-slider-input') !== input) return;
  const number = row.querySelector(':scope > .w-text.secondary.numeric');
  if (number && number.textContent !== snapshot.words) number.textContent = snapshot.words;
}
