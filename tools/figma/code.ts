// The editor receives only the layout projection. Source and edits stay
// in the UI iframe. Persist offsets, never the full source or its actions.
type Part = {
  id: string;
  kind: string;
  ui?: boolean;
  kids: Part[];
  params: Record<string, string>;
  fields: Record<string, { value: string | number }>;
};
type Snapshot = { widget: string; rect: number[]; children: Snapshot[]; semantics?: { label?: string } };
type RequestData = {
  type: string;
  width: number;
  dark: boolean;
  fingerprint: string;
  tree: Part;
  snapshot?: { root: Snapshot; viewport: number[] };
  image?: Uint8Array;
};
const relaunch = { ["__RELAUNCH__"]: 'Import or review a Tilo view' };
figma.root.setRelaunchData(relaunch);
figma.showUI(__html__, { width: 400, height: 640, themeColors: true });
const key = 'tilo-view-v1';
let busy = false;
function fallbackPaint(hex: string): SolidPaint[] {
  return [{ type: 'SOLID', color: figma.util.rgb('#' + hex) }];
}
function tag(z: SceneNode, id: string) {
  z.setPluginData(key, id);
}
function review(msg: RequestData) {
  if (figma.currentPage.selection.length !== 1) throw Error('Select one imported frame or a layer in it.');
  let root: BaseNode | null = figma.currentPage.selection[0];
  while (root && !root.getPluginData('tilo-file')) root = root.parent;
  if (!root || root.type !== 'FRAME' || root.getPluginData('tilo-file') !== msg.fingerprint)
    throw Error('Select the imported view and load the exact same source and view.');
  const changes: Record<string, unknown> = {};
  function walk(n: Part, z: FrameNode) {
    if (z.getPluginData(key) !== n.id) throw Error('Layer identity changed. Restore the original structure.');
    const order: string[] = [],
      fields: Record<string, unknown> = {};
    for (const child of z.children) {
      const id = child.getPluginData(key);
      if (id === 'visual') continue;
      if (id.startsWith('label:') && child.type === 'TEXT') {
        fields[id.slice(6)] = child.characters;
        continue;
      }
      const kid = n.kids.find((x) => x.id === id);
      if (!kid || child.type !== 'FRAME')
        throw Error(
          'Unmapped layer in ' + n.kind + '. Only layout, order and literal labels can be exported.',
        );
      order.push(id);
      walk(kid, child);
    }
    for (const [name, field] of Object.entries(n.fields)) {
      if (
        typeof field.value === 'string' &&
        ['0', 'title', 'text', 'label'].find((k) => typeof n.fields[k]?.value === 'string') === name &&
        !(name in fields)
      )
        throw Error('Restore the original literal label.');
    }
    if (n.fields.gap) fields.gap = z.itemSpacing;
    if (n.fields.padding) {
      if ([z.paddingRight, z.paddingTop, z.paddingBottom].some((x) => x !== z.paddingLeft))
        throw Error('Tilo padding must be uniform here.');
      fields.padding = z.paddingLeft;
    }
    let direction;
    if (!n.ui && ['row', 'stack'].includes(n.kind)) {
      if (!['HORIZONTAL', 'VERTICAL'].includes(z.layoutMode))
        throw Error('Keep auto layout on rows and stacks.');
      direction = z.layoutMode === 'HORIZONTAL' ? 'row' : 'stack';
    }
    changes[n.id] = { order, fields, direction };
  }
  walk(msg.tree, root);
  return changes;
}
async function create(msg: RequestData) {
  const width = Math.round(msg.width);
  if (!(width >= 220 && width <= 2400)) throw Error('Width must be 220–2400 px.');
  const fonts = await figma.listAvailableFontsAsync();
  const family = ['Tilo Sans', 'Instrument Sans', 'Inter'].find((f) =>
    fonts.some((x) => x.fontName.family === f && x.fontName.style === 'Regular'),
  );
  if (!family) throw Error('Enable Tilo Sans, Instrument Sans or Inter.');
  const regular = { family, style: 'Regular' };
  const strong =
    fonts.find((x) => x.fontName.family === family && /^Semi ?Bold$/.test(x.fontName.style))?.fontName ||
    regular;
  await Promise.all([figma.loadFontAsync(regular), figma.loadFontAsync(strong)]);
  const fg = msg.dark ? 'EDF2F7' : '17212D',
    paper = msg.dark ? '171D25' : 'FFFFFF',
    well = msg.dark ? '313D4C' : 'EBF0F5',
    accent = msg.dark ? '84B2FC' : '306BD7';
  const appearance = (await figma.variables.getLocalVariableCollectionsAsync()).find(
    (c) => c.name === 'Tilo • Appearance',
  );
  const mode = appearance?.modes.find((m) => m.name === (msg.dark ? 'Tilo dark' : 'Tilo light'));
  const vars = appearance
    ? (await figma.variables.getLocalVariablesAsync('COLOR')).filter(
        (v) => v.variableCollectionId === appearance.id,
      )
    : [];
  const roles: Record<string, string> = {
    [fg]: 'ink/primary',
    [paper]: 'surface/content',
    [well]: 'surface/raised',
    [accent]: 'intent/value',
    '198B58': 'intent/on',
  };
  function paint(hex: string) {
    const variable = vars.find((v) => v.name === roles[hex]);
    const base = fallbackPaint(hex);
    return variable ? [figma.variables.setBoundVariableForPaint(base[0], 'color', variable)] : base;
  }
  let count = 0,
    linked = 0;
  const catalog = new Map<string, ComponentNode>();
  for (const page of figma.root.children.filter((p) => /^0[2-9]   /.test(p.name))) {
    await page.loadAsync();
    for (const node of page.findAllWithCriteria({ types: ['COMPONENT'] })) {
      const name = node.parent?.type === 'COMPONENT_SET' ? node.parent.name : node.name;
      if (!catalog.has(name) || (name === 'Slider' && node.name === 'Value=50')) catalog.set(name, node);
    }
  }
  function frame(parent: FrameNode, name: string, w: number, h: number, fill?: string, r = 0) {
    const z = figma.createFrame();
    parent.appendChild(z);
    z.name = name;
    z.resize(Math.max(1, w), Math.max(1, h));
    z.fills = fill ? paint(fill) : [];
    z.cornerRadius = r;
    z.clipsContent = false;
    tag(z, 'visual');
    return z;
  }
  function label(p: FrameNode, str: string, size = 14, bold = false, color = fg) {
    const z = figma.createText();
    p.appendChild(z);
    z.fontName = bold ? strong : regular;
    z.fontSize = size;
    z.characters = str.slice(0, 4096);
    z.fills = paint(color);
    tag(z, 'visual');
    return z;
  }
  function draw(parent: FrameNode, n: Part, w: number, depth: number) {
    if (++count > 351 || depth > 32) throw Error('This view exceeds the component limit.');
    const row = n.kind === 'row',
      button = n.kind === 'Button',
      primary = button && n.params.role === '.primary';
    const z = frame(
      parent,
      n.ui ? 'ui.' + n.kind : n.kind,
      w,
      32,
      button ? (primary ? fg : well) : undefined,
      button ? 8 : 0,
    );
    tag(z, n.id);
    z.layoutMode = row ? 'HORIZONTAL' : 'VERTICAL';
    z.primaryAxisSizingMode = 'AUTO';
    z.counterAxisSizingMode = 'FIXED';
    const pad = Number(n.fields.padding?.value ?? (button ? 8 : 0));
    z.paddingLeft = z.paddingRight = z.paddingTop = z.paddingBottom = pad;
    z.itemSpacing = Number(n.fields.gap?.value ?? 8);
    if (row) {
      z.counterAxisAlignItems = 'CENTER';
      z.counterAxisSizingMode = 'AUTO';
      z.primaryAxisSizingMode = 'FIXED';
    }
    if (button) z.counterAxisAlignItems = 'CENTER';
    const inner = Math.max(1, w - 2 * pad);
    const field = ['0', 'title', 'text', 'label'].find((k) => typeof n.fields[k]?.value === 'string');
    const literal = field ? String(n.fields[field].value) : '';
    const control = n.kind === 'Slider' || n.kind === 'Checkbox' || n.kind === 'Toggle';
    const icon = n.kind === 'Icon' ? n.params['0'] : n.params.icon;
    const glyph = icon?.match(/^\.([a-z0-9_]+)$/)?.[1]?.replace(/_/g, '-');
    const master = catalog.get(glyph ? 'Icon/' + glyph : n.kind);
    if (
      !n.kids.length &&
      master &&
      !literal &&
      !control &&
      (!button || n.params.icon_only === 'true') &&
      n.kind !== 'Text'
    ) {
      const inst = master.createInstance();
      z.appendChild(inst);
      tag(inst, 'visual');
      if (glyph) inst.rescale(20 / inst.width);
      else if (inst.width > inner) inst.rescale(inner / inst.width);
      linked++;
    } else {
      if (field || (!n.kids.length && !control)) {
        const symbols: Record<string, string> = { sun: '☀', 'volume-2': '♪', 'volume-x': '×' };
        const s =
          literal ||
          (!field
            ? (
                symbols[glyph || ''] ||
                glyph ||
                n.params.title ||
                n.params.label ||
                n.params['0'] ||
                n.kind
              ).slice(0, 60)
            : '');
        const large = ['.title', '.heading', '.large_title'].includes(n.params.role);
        const t = label(
          z,
          s,
          large ? 20 : n.params.role === '.caption' ? 12 : button ? 13 : 14,
          large || button,
          primary ? paper : fg,
        );
        if (field) {
          if (literal.length > 4096) throw Error('Label is too long.');
          tag(t, 'label:' + field);
        }
        if (t.width > inner) {
          t.textAutoResize = 'HEIGHT';
          t.resize(inner, t.height);
        }
      }
      if (n.kind === 'Slider') {
        const level = Number(n.params.value),
          min = Number(n.params.min || 0),
          max = Number(n.params.max || 1);
        const f =
          Number.isFinite(level) && max > min ? Math.min(1, Math.max(0, (level - min) / (max - min))) : 0.5;
        const bar = frame(z, 'Slider', inner, 28);
        frame(bar, 'Track', inner, 8, well, 4).y = 10;
        if (f) frame(bar, 'Value', inner * f, 8, accent, 4).y = 10;
        const knob = frame(bar, 'Thumb', 18, 18, paper, 9);
        knob.x = (inner - 18) * f;
        knob.y = 5;
        knob.strokes = paint(accent);
        knob.strokeWeight = 2;
      } else if (control) {
        const on = n.params.value === 'true',
          toggle = n.kind === 'Toggle';
        const body = frame(z, n.kind, toggle ? 36 : 18, 20, on ? '198B58' : well, toggle ? 10 : 4);
        if (toggle) {
          const thumb = frame(body, 'Thumb', 16, 16, 'FFFFFF', 8);
          thumb.x = on ? 18 : 2;
          thumb.y = 2;
        } else if (on) label(body, '✓', 14, true, 'FFFFFF');
      }
    }
    const small = (kid: Part) =>
      ['Icon', 'Toggle', 'Checkbox'].includes(kid.kind) || kid.params.icon_only === 'true';
    const fixed = n.kids.filter(small).length;
    const share = Math.max(
      40,
      (inner - fixed * 40 - Math.max(0, n.kids.length - 1) * z.itemSpacing) /
        Math.max(1, n.kids.length - fixed),
    );
    for (const kid of n.kids) draw(z, kid, row ? (small(kid) ? 40 : share) : inner, depth + 1);
    if (!row && n.kids.length && !n.ui) z.counterAxisAlignItems = 'MIN';
    if (n.kind === 'Icon') z.counterAxisAlignItems = 'CENTER';
    return z;
  }
  const outer = figma.createFrame();
  try {
    if (appearance && mode) outer.setExplicitVariableModeForCollection(appearance, mode.modeId);
    outer.name = msg.snapshot
      ? 'Tilo • Inspection'
      : msg.image
        ? 'Tilo • Native render'
        : 'Tilo • ' + msg.tree.kind;
    outer.fills = paint(paper);
    outer.resize(width, 60);
    outer.cornerRadius = 14;
    if (msg.image) {
      if (msg.image.length > 8000000) throw Error('Use a PNG under 8 MB.');
      const img = figma.createImage(msg.image);
      const size = await img.getSizeAsync();
      outer.resize(width, (width * size.height) / size.width);
      outer.fills = [{ type: 'IMAGE', imageHash: img.hash, scaleMode: 'FIT' }];
    } else if (msg.snapshot) {
      const [w, h] = msg.snapshot.viewport;
      if (!(w > 0 && h > 0 && w <= 8192 && h <= 8192)) throw Error('Invalid inspection viewport.');
      outer.resize(w, h);
      outer.clipsContent = true;
      function visit(n: Snapshot, p: FrameNode, x: number, y: number, depth: number) {
        if (++count > 2200 || depth > 72) throw Error('Inspect a smaller viewport or view.');
        const [l, t, w, h] = n.rect;
        if (!n.rect.every(Number.isFinite)) throw Error('Invalid inspection geometry.');
        if (w <= 0 || h <= 0) return;
        const f = frame(p, n.widget, w, h);
        f.x = l - x;
        f.y = t - y;
        f.clipsContent = true;
        if (!n.children.length) {
          f.fills = paint(well);
          if (n.semantics?.label) label(f, String(n.semantics.label), 12);
        }
        for (const child of n.children) visit(child, f, l, t, depth + 1);
      }
      visit(msg.snapshot.root, outer, 0, 0, 0);
    } else {
      outer.layoutMode = 'VERTICAL';
      outer.primaryAxisSizingMode = 'AUTO';
      outer.counterAxisSizingMode = 'FIXED';
      outer.paddingLeft = outer.paddingRight = outer.paddingTop = outer.paddingBottom = 20;
      outer.setPluginData('tilo-file', msg.fingerprint);
      tag(outer, 'view');
      for (const n of msg.tree.kids) draw(outer, n, width - 40, 0);
    }
    const selection = figma.currentPage.selection[0]?.absoluteBoundingBox;
    outer.x = selection ? selection.x + selection.width + 80 : figma.viewport.center.x - outer.width / 2;
    outer.y = selection ? selection.y : figma.viewport.center.y - outer.height / 2;
    outer.setRelaunchData(relaunch);
    figma.currentPage.selection = [outer];
    figma.viewport.scrollAndZoomIntoView([outer]);
    return count + ' nodes · ' + linked + ' linked instances · ' + family;
  } catch (e) {
    outer.remove();
    throw e;
  }
}
figma.ui.onmessage = async (msg: RequestData) => {
  if (busy) return;
  busy = true;
  try {
    if (msg.type === 'review') figma.ui.postMessage({ edits: review(msg) });
    else if (msg.type === 'create') figma.ui.postMessage({ status: await create(msg) });
    else throw Error('Unexpected request.');
  } catch (e) {
    figma.ui.postMessage({ error: String(e) });
  } finally {
    busy = false;
  }
};

// Watch only the active page. Source stays in the iframe and review is opt-in.
let page = figma.currentPage;
let timer: number | undefined;
function invalidate() {
  if (timer !== undefined) clearTimeout(timer);
  timer = setTimeout(() => {
    timer = undefined;
    figma.ui.postMessage({ invalidated: true });
  }, 350);
}
page.on('nodechange', invalidate);
figma.on('selectionchange', invalidate);
figma.on('currentpagechange', () => {
  page.off('nodechange', invalidate);
  page = figma.currentPage;
  page.on('nodechange', invalidate);
  invalidate();
});
