// A clipboard write must start inside the user's gesture, in the browser
// that displayed the text. Shared by the browser shell and hosted pages.
export function readingCopies(surface, onToast) {
  const doc = surface.ownerDocument;
  const copies = new Map();
  async function copyReading(button) {
    const code = button.hasAttribute('data-copy-code');
    const text = () => {
      const {copyText, copyCode} = button.dataset;
      if (copyText != null) return copyText;
      if (copyCode && copyCode !== 'true' && copyCode !== '1') return copyCode;
      const block = button.closest('.w-code-block, .w-reading-code, .w-code-editor, pre');
      // Hosted documents keep an editable element per authored row. A
      // soft wrap is visual only. Empty rows still contribute a newline.
      const body = block?.querySelector(':scope > .tilo-code-body');
      if (body) {
        const lines = body.querySelectorAll(':scope > [data-paragraph=code] > .tilo-block');
        if (!lines.length || lines.length !== body.childElementCount) return null;
        return Array.from(lines, line => line.isContentEditable && line.childElementCount
          ? line.innerText.replace(/\n$/, '') : line.textContent).join('\n');
      }
      const source = block?.querySelector('code, textarea, pre');
      return source?.value ?? source?.textContent;
    };
    const value = text();
    const previous = copies.get(button);
    previous?.reset();
    const label = button.querySelector('span') ?? button;
    const original = label.textContent;
    let timer;
    const attempt = {current: () => surface.contains(button) && text() === value, reset() {
      clearTimeout(timer);
      copies.delete(button);
      if (button.hasAttribute('data-copied')) {
        delete button.dataset.copied;
        label.textContent = original;
      }
    }};
    copies.set(button, attempt);
    try {
      if (value == null) throw Error('Missing copy source');
      await doc.defaultView.navigator.clipboard.writeText(value);
    } catch {
      if (copies.get(button) !== attempt) return;
      attempt.reset();
      if (!surface.contains(button)) return;
      onToast(button.dataset.copyFailure || 'Could not copy to clipboard');
      return;
    }
    if (copies.get(button) !== attempt) return;
    if (!attempt.current()) return attempt.reset();
    if (!code && !button.dataset.copyDone) {
      attempt.reset();
      onToast('Copied to clipboard');
      return;
    }
    label.textContent = button.dataset.copyDone || 'Copied';
    button.dataset.copied = 'true';
    timer = setTimeout(attempt.reset, 1800);
  }

  return {
    handle(event) {
      const button = event.target?.closest?.('[data-copy-code], [data-copy-text]');
      if (!button || !surface.contains(button)) return false;
      event.preventDefault();
      event.stopPropagation();
      void copyReading(button);
      return true;
    },
    reconcile() {
      for (const copy of copies.values()) if (!copy.current()) copy.reset();
    },
    dispose() {
      for (const copy of copies.values()) copy.reset();
    },
  };
}
