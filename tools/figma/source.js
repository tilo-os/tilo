// A lossless edit lens over view calls. The compiler remains authoritative.
// Never evaluate a source expression or infer an action from a drawn layer.
const rhythm = { none: 0, tight: 4, related: 8, sibling: 12, section: 16, group: 24 };
function sourceViews(source) {
  if (!source.trim() || source.length > 500000) throw Error('Choose a .tl file of up to 500,000 characters.');
  const tokens = [],
    open = [],
    pairs = { '(': ')', '[': ']', '{': '}' };
  const pattern = /\/\/[^\n]*|"(?:\\[\s\S]|[^"\\])*"|[A-Za-z_][A-Za-z_0-9]*|\d+(?:\.\d+)?|[^\s]/g;
  let m;
  while ((m = pattern.exec(source))) {
    const value = m[0];
    if (value.startsWith('//')) continue;
    if (value === '"') throw Error('Unclosed string.');
    const t = { value, start: m.index, end: pattern.lastIndex, depth: open.length };
    if (Object.hasOwn(pairs, value)) open.push(tokens.length);
    if (')]}'.includes(value)) {
      const j = open.pop();
      if (j == null || pairs[tokens[j].value] !== value) throw Error('Unbalanced delimiters near ' + m.index);
      tokens[j].last = tokens.length;
    }
    tokens.push(t);
    if (open.length > 80 || tokens.length > 110000) throw Error('Choose a smaller view file.');
  }
  if (open.length) throw Error('Unclosed block.');
  const v = (i) => tokens[i]?.value;
  const views = [];
  for (let i = 0; i < tokens.length; i++) {
    if (tokens[i].depth || v(i) !== 'view' || v(i + 2) !== '(') continue;
    let k = tokens[i + 2].last + 1;
    while (k < tokens.length && v(k) !== '{' && v(k) !== 'view') k++;
    if (v(k) === '{') views.push({ name: v(i + 1), k });
  }
  if (!views.length) throw Error('No view definition found. Include the view signature and body.');
  const range = (a, b) => source.slice(tokens[a].start, tokens[b].end);
  function tree(view) {
    let count = 0;
    function children(k, depth) {
      if (depth > 30) throw Error('This view is too deeply nested.');
      const out = [];
      for (let i = k + 1; i < tokens[k].last;) {
        const head = i,
          ui = v(i) === 'ui' && v(i + 1) === '.';
        if (ui) i += 2;
        const name = v(i),
          layout = ['row', 'stack', 'grid', 'layers', 'scroll', 'split', 'page', 'flow'].includes(name);
        // Control-flow braces are traversed for a structural preview, but
        // source ranges never cross their boundaries.
        if (!ui && !layout) {
          if (name === '{') out.push(...children(i, depth + 1));
          i = (tokens[i].last ?? i) + 1;
          continue;
        }
        const args = v(i + 1) === '(' ? i + 1 : null;
        let after = args ? tokens[args].last + 1 : i + 1;
        const block = v(after) === '{' ? after : null;
        if (!args && !block) {
          i++;
          continue;
        }
        if (++count > 350) throw Error('Choose a view with at most 350 components.');
        const end = block ? tokens[block].last : after - 1;
        const n = {
          id: String(tokens[head].start),
          start: tokens[head].start,
          end: tokens[end].end,
          kind: name,
          ui,
          args,
          params: {},
          kids: [],
          fields: {},
          block,
          head,
        };
        if (args) {
          let j = args + 1,
            index = 0;
          while (j < tokens[args].last) {
            let last = j;
            while (last < tokens[args].last && v(last) !== ',') last = (tokens[last].last ?? last) + 1;
            if (j < last) {
              const named = v(j + 1) === ':',
                key = named ? v(j) : String(index++),
                a = named ? j + 2 : j;
              if (a >= last) throw Error('Incomplete argument in ' + name);
              const raw = range(a, last - 1);
              n.params[key] = raw;
              if (
                last === a + 1 &&
                raw.startsWith('"') &&
                !/[{}]/.test(raw) &&
                ['0', 'label', 'title', 'text'].includes(key)
              ) {
                try {
                  n.fields[key] = { start: tokens[a].start, end: tokens[a].end, value: JSON.parse(raw) };
                } catch {}
              }
              if (
                ['gap', 'padding'].includes(key) &&
                /^\.[a-z]+$/.test(raw) &&
                Object.hasOwn(rhythm, raw.slice(1))
              )
                n.fields[key] = {
                  start: tokens[a].start,
                  end: tokens[last - 1].end,
                  value: rhythm[raw.slice(1)],
                };
            }
            j = last + 1;
          }
        }
        if (block) n.kids = children(block, depth + 1);
        out.push(n);
        i = end + 1;
      }
      return out;
    }
    const n = {
      id: 'view',
      kind: view.name,
      kids: children(view.k, 0),
      fields: {},
      params: {},
      start: 0,
      end: source.length,
    };
    if (!n.kids.length)
      throw Error('This view has no direct layout or ui calls. Import its rendered inspection instead.');
    return n;
  }
  return { views, tree, tokens };
}
function reviewSource(source, root, edits) {
  const changes = [];
  function render(n) {
    const e = edits[n.id];
    if (!e) throw Error('Missing ' + n.kind + '. Restore the original layers before exporting.');
    const patches = [];
    function patch(start, end, value) {
      if (value === source.slice(start, end)) return;
      changes.push({
        line: source.slice(0, start).split('\n').length,
        from: source.slice(start, end),
        to: value,
      });
      patches.push({ start, end, value });
    }
    if (e.direction && e.direction !== n.kind) {
      if (!['row', 'stack'].includes(n.kind) || !['row', 'stack'].includes(e.direction))
        throw Error('Only rows and stacks can change direction.');
      patch(n.start, n.start + n.kind.length, e.direction);
    }
    for (const [key, next] of Object.entries(e.fields || {})) {
      const field = n.fields[key];
      if (!field || field.value === next) continue;
      let value;
      if (typeof field.value === 'number') {
        const role = Object.keys(rhythm).find((k) => rhythm[k] === next);
        if (!role) throw Error('Use a Tilo spacing step of 0, 4, 8, 12, 16 or 24 px.');
        value = '.' + role;
      } else {
        if (typeof next !== 'string' || /[{}\x00-\x1f]/.test(next))
          throw Error('Only single-line literal text can be exported.');
        value = JSON.stringify(next);
      }
      patch(field.start, field.end, value);
    }
    const order = e.order || [],
      expected = n.kids.map((t) => t.id);
    if (
      order.length !== expected.length ||
      new Set(order).size !== order.length ||
      order.some((id) => !expected.includes(id))
    )
      throw Error('Restore added, removed or reparented layers before exporting.');
    const moved = expected.some((id, i) => id !== order[i]);
    if (
      moved &&
      (!['row', 'stack'].includes(n.kind) ||
        n.kids.some((child, i) => i && !/^\s*$/.test(source.slice(n.kids[i - 1].end, child.start))))
    )
      throw Error(
        'Only adjacent children of a row or stack may move. Keep conditions, comments and slots in place.',
      );
    const children = new Map(n.kids.map((k) => [k.id, render(k)]));
    n.kids.forEach((k, i) => patches.push({ start: k.start, end: k.end, value: children.get(order[i]) }));
    if (moved)
      changes.push({
        line: source.slice(0, n.start).split('\n').length,
        from: n.kids.map((x) => x.kind).join(', '),
        to: order.map((id) => n.kids.find((x) => x.id === id).kind).join(', '),
      });
    let result = source.slice(n.start, n.end);
    for (const change of patches.sort((a, b) => b.start - a.start))
      result = result.slice(0, change.start - n.start) + change.value + result.slice(change.end - n.start);
    return result;
  }
  const result = render(root);
  return { result, changes };
}
