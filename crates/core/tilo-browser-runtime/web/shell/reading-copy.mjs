// A clipboard write must start inside the user's gesture, in the browser
// that displayed the text. Shared by the browser shell and hosted pages.
export function readingCopies(surface, onToast) {
  const doc = surface.ownerDocument;
  const copies = new Map();
  // Wrapping collapses the horizontal scroll range to zero. Keep the
  // reading column with its sample through streamed updates and reflow.
  const columns = new WeakMap();
  function toggleWrap(button) {
    // A sticky header can be hundreds of lines below the start of a
    // sample. Keep the text just beneath it in place through reflow.
    const head = button.closest('.w-code-head');
    if (!head) return;
    const body = head.parentElement.querySelector(':scope > .w-reading-code, :scope > .tilo-code-body');
    const wrapping = button.getAttribute('aria-pressed') !== 'true';
    if (body && wrapping) columns.set(body, body.scrollLeft);
    const edge = head.getBoundingClientRect();
    let anchor, pane, top;
    if (body && body.getBoundingClientRect().top < edge.bottom - 1) {
      const point = doc.caretPositionFromPoint?.(edge.left + 16, edge.bottom + 10);
      if (point && body.contains(point.offsetNode)) {
        anchor = doc.createRange();
        const {offsetNode: node, offset} = point;
        anchor.setStart(node, offset);
        // A collapsed caret at a soft break can belong to the line above
        // the visible character. Measure the character on the reading line.
        if (node.nodeType === Node.TEXT_NODE && offset < node.length && node.data[offset] !== '\n') {
          anchor.setEnd(node, offset + 1);
        } else {
          anchor.collapse(true);
        }
        top = anchor.getBoundingClientRect().top;
        pane = head.parentElement;
        while (pane && !pane.scrollTop) pane = pane.parentElement;
      }
    }
    button.setAttribute('aria-pressed', String(wrapping));
    if (body && !wrapping && columns.has(body)) {
      body.scrollLeft = columns.get(body);
      columns.delete(body);
    }
    if (pane) pane.scrollTop += anchor.getBoundingClientRect().top - top;
  }

  // A later attempt owns the control, even when the first clipboard
  // write settles last. Icon buttons keep their accessible label.
  function begin(button, current, label) {
    copies.get(button)?.reset();
    const original = label?.textContent;
    let timer;
    const attempt = {
      current: () => surface.contains(button) && current(),
      reset() {
        clearTimeout(timer);
        copies.delete(button);
        if (button.hasAttribute('data-copied')) {
          delete button.dataset.copied;
          if (label) label.textContent = original;
        }
      },
      finish(showConfirmation) {
        if (copies.get(button) !== attempt) return false;
        if (!attempt.current()) { attempt.reset(); return false; }
        if (!showConfirmation) { attempt.reset(); return true; }
        if (label) label.textContent = button.dataset.copyDone || 'Copied';
        button.dataset.copied = 'true';
        timer = setTimeout(attempt.reset, 1800);
        return true;
      },
    };
    copies.set(button, attempt);
    return attempt;
  }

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
    const attempt = begin(button, () => text() === value, button.querySelector('span') ?? button);
    try {
      if (value == null) throw Error('Missing copy source');
      await doc.defaultView.navigator.clipboard.writeText(value);
    } catch {
      if (attempt.finish(false)) onToast(button.dataset.copyFailure || 'Could not copy to clipboard');
      return;
    }
    const inline = code || !!button.dataset.copyDone;
    if (attempt.finish(inline) && !inline) onToast('Copied to clipboard');
  }

  return {
    beginIcon(button, current) { return begin(button, current); },
    clear(button) { copies.get(button)?.reset(); },
    handle(event) {
      const button = event.target?.closest?.('[data-copy-code], [data-copy-text], .w-code-wrap');
      if (!button || !surface.contains(button)) return false;
      event.preventDefault();
      event.stopPropagation();
      if (button.classList.contains('w-code-wrap')) {
        toggleWrap(button);
      } else {
        void copyReading(button);
      }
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
