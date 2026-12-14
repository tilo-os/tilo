import assert from 'node:assert/strict';
import test from 'node:test';
import {nativeChatAction, nativeChatRows} from './native-chat.mjs';

const me = '11'.repeat(32);
const other = '22'.repeat(32);
const who = {agent: {id: 'scout', person: me}};
const human = {person: me};
const channel = `direct:[{"person":"${me}"},{"agent":"scout"}]`;
const conversation = {app: 'so.tilo.chat', kind: 'tl.so.tilo.chat.Direct', id: 'root-conversations/k0123', label: 'Scout'};
const read = {provider: 'record:so.tilo.chat:', address: {resource: 'chat.messages', action: 'read'}};
const send = {provider: 'record:so.tilo.chat:', address: {resource: 'chat.workspace', action: 'send'}};
const first = {to: [{kind: 'agent', id: 'scout', name: 'Scout'}], text: 'Check this.', attached: []};
const request = {where: {channel}, fields: ['text', 'author', 'ts'], pageSize: 60};
const reference = {app: 'so.tilo.chat', kind: 'tl.so.tilo.chat.Message', id: 'root-conversations/ione', label: 'Check this.'};

// Match the tilolang read projection. The authors are in the creation log,
// references use raw ids and nested collections in a row have only counts.
const person = member => ({actor: {member}});
const msg = (id, member, body, extra = {}) => ({
  type: 'Message', kind: 'tl.so.tilo.chat.Message', id, item: 'tl:so.tilo.chat:' + id,
  fields: {body, reasoning: 'private', parts: {count: 0}, attachments: {count: 0}, ...extra},
  created: {who: person(member), owner: person(member), at: '2026-12-14T16:04:40Z'},
});
const direct = (items, people = [who, human], next) => ({
  kind: conversation.kind, id: conversation.id, fields: {
    name: 'Scout', people: {items: people.map(person), count: people.length},
    messages: {items, count: items.length, next}, threads: {items: ['not this conversation']},
  },
});
const success = value => ({state: 'succeeded', output: {value, resources: []}});
function session(...responses) {
  const calls = [];
  const peer = {userPublicKey: me, workspace: 'studio', actions: {
    async once(target, args, options) {
      calls.push({target, args, options});
      const answer = responses.shift();
      assert.notEqual(answer, undefined, 'unexpected extra call');
      return {invocation: options?.invocation ?? `request-${calls.length}`,
        ...(typeof answer === 'function' ? answer(peer) : answer)};
    },
  }};
  return {peer, calls};
}

test('the native mount can narrow its reads by conversation, without intercepting other actions', async () => {
  const descriptor = nativeChatRows().find(row => row.resource_kind === 'chat.messages' && row.address.action === 'read');
  assert.deepEqual(descriptor.address, read.address);
  assert.ok(['where', 'fields'].every(field => descriptor.params.some(p => p.name === field)));
  const {peer, calls} = session();
  for (const target of [{...read, provider: 'so.tilo.notes'}, {...read, address: {resource: 'chat.agent', action: 'read'}}]) {
    assert.equal(await nativeChatAction(peer, target, request), null);
  }
  assert.deepEqual(calls, []);
});

test('opening an empty conversation creates nothing and trusts no other identity from the channel key', async () => {
  const {peer, calls} = session(success(null));
  for (const invalid of [undefined, 'general', channel.replace(me, other), 'direct:[]', 'direct:broken',
    `direct:[{"person":"${me}"},{"agent":"scout"},{"person":"${other}"}]`]) {
    await assert.rejects(nativeChatAction(peer, read, {where: {channel: invalid}}), {code: 'unknown_resource'});
  }
  assert.deepEqual((await nativeChatAction(peer, read, request)).output.value.messages, []);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].target.address.action, 'conversation_with');
  assert.deepEqual(calls[0].args, {who});
});

test('sending to a new or existing direct uses only the explicitly uploaded files and the signed-in actor', async () => {
  const blob = 'dd'.repeat(32);
  const {peer, calls} = session(success(conversation), success(reference));
  const sent = await nativeChatAction(peer, send, {
    ...first, attached: [{kind: 'file', name: 'brief.txt', blob, size: 123}],
  }, {invocation: 'one-explicit-send'});
  assert.equal(sent.output.value.accepted, true);
  assert.equal(decodeURIComponent(sent.output.value.message), reference.id);
  assert.deepEqual(calls.map(c => c.target.address), [
    {resource: 'tl:so.tilo.chat', action: 'message_person'},
    {resource: 'tl:so.tilo.chat:' + conversation.id, action: 'send'},
  ]);
  assert.deepEqual(calls[0].args, {who});
  assert.deepEqual(calls[1].args, {body: first.text, attachments: [{content: 'tilo.content:' + blob, name: 'brief.txt', size: 123}]});
  assert.equal(calls[1].options.invocation, 'one-explicit-send');
  assert.notEqual(calls[0].options?.invocation, calls[1].options.invocation);
});

// TiloFiles.put sends pixel dimensions for an uploaded image and byte
// length for an ordinary file. A sealed content reference keeps its key.
const image = {kind: 'image', name: 'Plan.png', blob: 'ac'.repeat(32) + '.' + 'A'.repeat(43), w: 1440, h: 900};
const file = {kind: 'file', name: 'Plan.txt', blob: '23'.repeat(32), size: 81};

test('an image and a file travel in one send without treating pixel dimensions as bytes', async () => {
  const {peer, calls} = session(success(conversation), success(reference));
  const result = await nativeChatAction(peer, send, {...first, attached: [image, file]}, {invocation: 'both'});
  assert.equal(result.output.value.accepted, true);
  assert.deepEqual(calls.map(call => call.target.address.action), ['message_person', 'send']);
  assert.equal(calls[1].options.invocation, 'both');
  assert.deepEqual(calls[1].args, {body: first.text, attachments: [
    {name: image.name, content: 'tilo.content:' + image.blob},
    {name: file.name, content: 'tilo.content:' + file.blob, size: 81},
  ]});
});

test('an attachment-only request keeps its original empty body and follows the one send receipt', async () => {
  for (const attachment of [image, file]) {
    const {peer, calls} = session(success(conversation), {state: 'accepted'});
    const observed = [];
    peer.actions.observe = async invocation => { observed.push(invocation); return {invocation, ...success(reference)}; };
    const sent = await nativeChatAction(peer, send, {...first, text: '', attached: [attachment]}, {invocation: 'one-send'});
    assert.equal(sent.output.value.accepted, true);
    assert.deepEqual(observed, ['one-send']);
    assert.equal(calls.length, 2);
    assert.equal(calls[1].args.body, '');
    assert.equal(calls[1].args.attachments.length, 1);
    assert.equal(calls[1].args.attachments[0].name, attachment.name);
    assert.equal(calls[1].args.turn, undefined);
    assert.equal(calls[1].args.draft, undefined);
  }
  // A package without attachment-only support must keep its denial.
  const refused = session(success(conversation), {state: 'failed', error: {code: 'record_action_failed'}});
  await assert.rejects(nativeChatAction(refused.peer, send, {...first, text: '', attached: [image]}),
    {code: 'record_action_failed'});
  assert.equal(refused.calls.length, 2);
});

test('invalid attachments reject the entire outgoing message before any call', async () => {
  const {peer, calls} = session();
  for (const bad of [
    null, {...image, kind: 'unsupported'}, {...image, name: ' '}, {...image, blob: 'not-a-content-reference'},
    {...image, blob: 'tilo.content:' + image.blob}, {...image, w: 0}, {...image, h: -1},
    {...image, w: 1.5}, {...image, w: null}, {...image, h: '900'}, {...image, w: 2 ** 53},
    {...file, size: null}, {...file, size: 1.25}, {...file, size: -1}, {...file, blob: 'https://example.invalid/a'},
  ]) {
    await assert.rejects(nativeChatAction(peer, send, {...first, attached: [file, bad]}), {code: 'invalid_argument'});
  }
  for (const attached of [[], null, 'not a list']) {
    await assert.rejects(nativeChatAction(peer, send, {...first, text: '', attached}), {code: 'invalid_argument'});
  }
  assert.deepEqual(calls, []);
});

test('cancellation before or during delivery never sends partial text or repeats the upload', async () => {
  const payload = {...first, attached: [image]};
  for (const steps of [[{state: 'cancelled'}], [success(conversation), {state: 'cancelled'}]]) {
    const {peer, calls} = session(...steps);
    await assert.rejects(nativeChatAction(peer, send, payload), {code: 'cancelled'});
    assert.equal(calls.length, steps.length);
    if (calls.length === 2) assert.equal(calls[1].args.attachments[0].content, 'tilo.content:' + image.blob);
  }
  const controller = new AbortController();
  const {peer, calls} = session(() => { controller.abort(); return success(conversation); });
  await assert.rejects(nativeChatAction(peer, send, payload, {signal: controller.signal}), {code: 'cancelled'});
  await assert.rejects(nativeChatAction(peer, send, payload, {signal: controller.signal}), {code: 'cancelled'});
  assert.equal(calls.length, 1);
});

test('a denied start, changed identity or failed send never leads to another send', async () => {
  const denied = Object.assign(new Error('Cannot post here'), {code: 'not_permitted'});
  const refused = session(() => { throw denied; });
  await assert.rejects(nativeChatAction(refused.peer, send, first), error => error === denied);
  assert.equal(refused.calls.length, 1);
  for (const key of ['workspace', 'userPublicKey']) {
    const changed = session(peer => { peer[key] = 'changed'; return success(conversation); });
    await assert.rejects(nativeChatAction(changed.peer, send, first), {code: 'unanswered'});
    assert.equal(changed.calls.length, 1);
  }
  const stopped = session(success(conversation), {state: 'failed', error: {code: 'not_permitted', message: 'Cannot post here'}});
  await assert.rejects(nativeChatAction(stopped.peer, send, first), {code: 'not_permitted', message: 'Cannot post here'});
  assert.equal(stopped.calls.length, 2);
});

test('only the newest messages reach Swift, with the right roles, timestamps, full body and reply identity', async () => {
  const one = msg(reference.id, human, first.text);
  const two = msg('root-conversations/itwo', who, {truncated: true, text: 'Spl'}, {reply_to: reference});
  const {peer, calls} = session(success(conversation),
    success(direct([msg('root-conversations/izero', human, 'old'), one], undefined, one.item)),
    success(direct([two])), success({...two, fields: {...two.fields, body: 'Split costs.'}}));
  const rows = (await nativeChatAction(peer, read, {...request, pageSize: 2})).output.value.messages;
  assert.deepEqual(rows.map(m => [m.author, m.text]), [[{agent: 'scout'}, 'Split costs.'], [human, first.text]]);
  assert.equal(rows[0].channel, channel);
  assert.equal(rows[0].ts, Date.parse(two.created.at) / 1000);
  assert.equal(rows[0].answers, rows[1].item.split('/').at(-1));
  assert.equal('reasoning' in rows[0], false);
  assert.equal(calls[2].args.after, one.item);
  assert.equal(calls[3].target.address.resource, two.item);
});

test('opening a file reads its message again through the authorized conversation', async () => {
  const message = msg(reference.id, human, first.text, {attachments: {count: 1}});
  const blob = 'ac'.repeat(32);
  const complete = msg(reference.id, human, first.text, {attachments: {count: 1, items: [
    {fields: {name: 'brief.txt', size: 4, blob: 'tilo-blob://' + blob}},
  ]}});
  const dm = success(direct([message]));
  const {peer} = session(success(conversation), dm, success(complete), success(conversation), dm, success(complete),
    success(conversation), success(direct([])));
  const [row] = (await nativeChatAction(peer, read, request)).output.value.messages;
  const target = {...read, address: {resource: row.item, action: 'read'}};
  const opened = await nativeChatAction(peer, target, {});
  assert.deepEqual(opened.output.value.attachments, [{name: 'brief.txt', size: 4, kind: 'file', blob}]);
  await assert.rejects(nativeChatAction(peer, target, {}), {code: 'unknown_resource'});
});

test('the stored media type identifies the image and preserves attachment order on readback', async () => {
  const summary = msg(reference.id, human, '', {attachments: {count: 2}});
  const detail = msg(reference.id, human, '', {attachments: {count: 2, items: [
    {fields: {name: image.name, size: 48213, media: 'image/png', blob: 'tilo-blob://' + image.blob}},
    {fields: {name: file.name, size: file.size, media: 'text/plain', blob: 'tilo-blob://' + file.blob}},
  ]}});
  const {peer, calls} = session(success(conversation), success(direct([summary])), success(detail));
  const [entry] = (await nativeChatAction(peer, read, request)).output.value.messages;
  assert.deepEqual(entry.attachments, [
    {kind: 'image', name: image.name, size: 48213, blob: image.blob}, file,
  ]);
  assert.deepEqual(calls.map(c => c.target.address.action), ['conversation_with', 'read', 'read']);
});

test('a changed participant or a lookalike agent for another person cannot answer a direct read', async () => {
  const teammate = {agent: {id: 'scout', person: other}};
  for (const dm of [direct([], [human, teammate]), direct([], [human, who, {person: other}]),
    direct([msg(reference.id, teammate, 'not theirs')])]) {
    const {peer} = session(success(conversation), success(dm));
    await assert.rejects(nativeChatAction(peer, read, request), {code: 'unknown_resource'});
  }
});

test('refresh reads only the visible tail, repairs a shortened page and always rechecks access', async () => {
  const one = msg('root-conversations/m1', human, 'One');
  const two = msg('root-conversations/m2', human, 'Two');
  const three = msg('root-conversations/m3', who, 'Three');
  const four = msg('root-conversations/m4', who, 'Four');
  const latest = {...request, pageSize: 2};
  const {peer, calls} = session(
    success(conversation), success(direct([one, two, three])),
    success(conversation), success(direct([two, three, four])),
    success(conversation), success(direct([four])), success(direct([one, two, four])),
    success(conversation), {state: 'failed', error: {code: 'not_permitted', message: 'Access revoked'}},
  );
  const words = async () => (await nativeChatAction(peer, read, latest)).output.value.messages.map(m => m.text);
  assert.deepEqual(await words(), ['Three', 'Two']);
  assert.deepEqual(await words(), ['Four', 'Three']);
  assert.equal(calls[3].args.after, one.item);
  assert.deepEqual(await words(), ['Four', 'Two']);
  assert.equal(calls[5].args.after, two.item);
  assert.equal(calls[6].args.after, undefined);
  await assert.rejects(words(), {code: 'not_permitted', message: 'Access revoked'});
});

test('scheduled instructions identify a cause for Swift without entering the transcript', async () => {
  const cause = msg('root-conversations/m1', human, 'Private event payload');
  cause.created.who = {actor: {automation: 'event-1'}};
  const reply = msg('root-conversations/m2', who, 'The report is ready.', {reply_to: cause});
  const {peer} = session(success(conversation), success(direct([cause, reply])));
  const [answer, event] = (await nativeChatAction(peer, read, request)).output.value.messages;
  assert.equal(event.text, '');
  assert.equal(event.author.bot, 'event-1');
  assert.equal(event.cause.key, 'event-1');
  assert.equal(answer.parent, event.item.split('/').at(-1));
});

test('malformed responses and a repeated cursor cannot look like a successful empty transcript', async () => {
  const msg1 = msg(reference.id, human, first.text);
  for (const answers of [
    [success(undefined)],
    [success({...conversation, app: 'unrelated'})],
    [success(conversation), success({kind: conversation.kind, id: conversation.id})],
    [success(conversation), success(direct([msg1], undefined, msg1.item)), success(direct([msg1], undefined, msg1.item))],
  ]) {
    const {peer} = session(...answers);
    await assert.rejects(nativeChatAction(peer, read, request), {code: 'unavailable'});
  }
});
