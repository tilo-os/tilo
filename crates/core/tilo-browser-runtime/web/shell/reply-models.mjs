// The page can display the model of a direct answer without reading the
// invocation listing, its prompt, tool output or any waiting questions.
export function followReplyModels(client, mod, handle, render) {
  if (!mod.web_reply_model_reads || !mod.web_set_reply_models) return null;
  const {workspace, peer} = client;
  const person = peer?.userPublicKey;
  if (!workspace || !person || peer.workspace !== workspace) return null;
  let epoch = 0, timer, previous = '', applying = false, visible = true, disposed = false;
  let scheduled = false, incomplete = false;

  const current = () => !disposed && visible && client.peer === peer
    && peer.workspace === workspace && client.workspace === workspace
    && peer.userPublicKey === person && peer.resourceScope?.workspace === workspace;

  function show(values) {
    applying = true;
    try {
      const result = JSON.parse(mod.web_set_reply_models(handle, workspace, JSON.stringify(values)));
      if (result.ok && typeof result.body === 'string') render(result.body);
    } finally {
      applying = false;
    }
  }

  function clear() {
    ++epoch;
    clearTimeout(timer);
    if (previous) show(null);
    previous = '';
    incomplete = false;
  }

  async function refresh(attempt = 0) {
    if (!current()) return clear();
    const {records} = JSON.parse(mod.web_reply_model_reads(handle));
    if (!Array.isArray(records) || !records.length) return;
    const keys = records.filter(key => typeof key === 'string' && key.startsWith('reply-model/')).slice(0, 64);
    if (!keys.length) return clear();
    const signature = JSON.stringify(keys);
    if (previous === signature && !attempt) return;
    previous = signature;
    clearTimeout(timer);
    const generation = ++epoch;
    const captions = Object.create(null);
    let waiting = false;
    // A transcript can have many old messages. Bound concurrent signed reads.
    for (let i = 0; i < keys.length; i += 4) {
      if (generation !== epoch || !current()) return;
      await Promise.all(keys.slice(i, i + 4).map(async key => {
        try {
          const read = await client.read('tilo.invocations', key, {throwOnError: true, noDedupe: true});
          const row = read?.records?.[0];
          if (read?.records?.length !== 1 || row?.record !== key) return;
          if (row.absent) {
            waiting = true;
            return;
          }
          const value = row.value;
          if (typeof value?.model !== 'string' || !value.model.trim()
              || typeof value.provider !== 'string' || Object.keys(value).length !== 2) return;
          captions[key] = {provider: value.provider, model: value.model};
        } catch { /* Missing and refused captions stay unavailable. */ }
      }));
    }
    if (generation !== epoch) return;
    if (!current()) return clear();
    incomplete = waiting;
    show(captions);
    // The last Chat write can land just before the turn settles. Recheck
    // only this bounded read, without reissuing an action or model call.
    if (waiting && attempt < 3) {
      timer = setTimeout(() => void refresh(attempt + 1), 500 * 2 ** attempt);
    }
  }

  function changed() {
    if (scheduled || applying || disposed || !visible) return;
    scheduled = true;
    queueMicrotask(() => {
      scheduled = false;
      if (!disposed) void refresh();
    });
  }
  const unsubscribe = peer.onStatus?.(() => { if (current()) changed(); else clear(); });
  return {
    changed,
    clear,
    hydrated() {
      if (incomplete) {
        clearTimeout(timer);
        void refresh(1);
      } else {
        changed();
      }
    },
    setVisible(value) {
      visible = value;
      if (value) changed();
      else clear();
    },
    dispose() {
      disposed = true;
      ++epoch;
      clearTimeout(timer);
      unsubscribe?.();
    },
  };
}
