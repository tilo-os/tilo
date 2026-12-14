import assert from 'node:assert/strict';
import test from 'node:test';
import {nativeAgentAction} from './native-agents.mjs';

const person = '11'.repeat(32);
const other = '22'.repeat(32);
const workspace = '061bfe6e-7e7e-47fd-8506-31f57ed0b9ae';
const roster = 'derived:tilo.workspace.agent@tab:0000000000000000';
const address = (resource = 'chat.agent', action = 'read') =>
  ({provider: 'record:so.tilo.chat:', address: {resource, action}});
const agents = {
  critic: {id: 'critic', name: 'Critic', acts_for: person, created_at: 23, runs_on: []},
  scout: {id: 'scout', name: 'Scout', acts_for: person, created_at: 17, runs_on: [{ticket: 'private'}]},
};
const reading = value => ({revision: '4', records: [{record: roster, value}]});
function synthetic(read = async () => reading({agents, 'tilo:version': 1})) {
  const reads = [], writes = [];
  const peer = {
    workspace, userPublicKey: person,
    actions: {
      read(...args) { reads.push(args); return read(...args); },
      async once(...args) {
        writes.push(args);
        return {state: 'succeeded', invocation: args[2]?.invocation, output: {value: {agent: 'assistant'}}};
      },
    },
  };
  return {peer, reads, writes};
}

test('an installed Assistant finds its existing agent in the workspace roster without writing', async () => {
  const {peer, reads, writes} = synthetic();
  const result = await nativeAgentAction(peer, address(), null);
  assert.equal(result.state, 'succeeded');
  assert.deepEqual(reads, [['tilo.workspace', roster]]);
  const rows = result.output.value.agents;
  assert.deepEqual(rows.map(row => row.id), ['critic', 'scout']);
  const first = rows.filter(row => row.keeper.person === person && row.state === 'active' && !row.mcp_client && !row.sub)
    .sort((a, b) => a.created_at - b.created_at)[0];
  assert.equal(first.id, 'scout');
  assert.equal(first.name, 'Scout');
  assert.equal('on_host' in first, false);
  assert.equal('runs_on' in first, false);
  const item = await nativeAgentAction(peer, address(first.item), {});
  assert.deepEqual(item.output.value, first);
  assert.deepEqual(writes, []);
});

test('the roster keeps paused, retired, connected and subordinate agents distinct and reveals no sibling owner', async () => {
  const {peer, writes} = synthetic(async () => reading({agents: [
    {...agents.scout, state: {$variant: 'paused'}},
    {...agents.critic, state: 'retired'},
    {id: 'external', name: 'Editor', acts_for: person, mcp_client: 'editor'},
    {id: 'child', name: 'Analyst', acts_for: person, sub: {
      started_by: 'scout', role: 'Analyst', job: 'Private brief', notes: [{text: 'Prior notes'}],
      coding: {harness_name: 'Local', session: 'Private session'},
    }},
    {id: 'elsewhere', name: 'Another', acts_for: other},
  ]}));
  const result = await nativeAgentAction(peer, address(), {});
  const rows = result.output.value.agents;
  assert.deepEqual(rows.map(row => row.state), ['paused', 'retired', 'active', 'active']);
  assert.equal(rows[2].mcp_client, 'editor');
  assert.deepEqual(rows[3].sub, {started_by: 'scout', role: 'Analyst', coding: {harness_name: 'Local'}});
  await assert.rejects(nativeAgentAction(peer, address('chat.agent/agents/elsewhere')), {code: 'unknown_action'});
  assert.deepEqual(writes, []);
});

test('an unavailable or incomplete read cannot look like an empty roster', async () => {
  for (const answer of [
    null, {}, {records: []}, {records: [{record: roster, arriving: true}]}, reading({}),
    {records: [{record: 'another', value: {agents}}]},
    reading({agents: {scout: {...agents.scout, id: 'other'}}}),
    reading({agents: [{id: 'missing-keeper'}]}),
    reading({agents: [{...agents.scout, state: 'invalid'}]}),
  ]) {
    const {peer, writes} = synthetic(async () => answer);
    await assert.rejects(nativeAgentAction(peer, address()), {code: 'unavailable'});
    assert.deepEqual(writes, []);
  }
  const {peer} = synthetic(async () => ({records: [{record: roster, absent: true}]}));
  assert.deepEqual((await nativeAgentAction(peer, address())).output.value.agents, []);
  const denied = Object.assign(new Error('No grant'), {code: 'not_permitted'});
  peer.actions.read = async () => { throw denied; };
  await assert.rejects(nativeAgentAction(peer, address()), error => error === denied);
});

test('only the active person is named, with the same typed identity as the direct conversation', async () => {
  const {peer, reads} = synthetic(async () => ({records: [{record: 'workspace/members', value: {people: [
    {actor: {member: {person: other}}, name: 'Other'},
    {actor: {member: {person}}, name: 'Ada', photo: 'omitted', owner: true},
  ]}}]}));
  const me = address(`chat.workspace/people/${person}`);
  const result = await nativeAgentAction(peer, me);
  assert.deepEqual(result.output.value, {id: {person}, name: 'Ada'});
  await assert.rejects(nativeAgentAction(peer, address(`chat.workspace/people/${other}`)), {code: 'unknown_action'});
  assert.deepEqual(reads, [['tilo.workspace', 'workspace/members']]);
  const removed = synthetic(async () => ({records: [{record: 'workspace/members', value: {
    people: [{actor: {member: {person}}, removed: true}],
  }}]}));
  await assert.rejects(nativeAgentAction(removed.peer, me), {code: 'unavailable'});
  for (const field of ['workspace', 'userPublicKey']) {
    const changed = synthetic(async () => {
      changed.peer[field] = 'changed';
      return reading({agents});
    });
    await assert.rejects(nativeAgentAction(changed.peer, address()), {code: 'unavailable'});
  }
});

test('a pending creation follows its own receipt and never reissues a write after a lost answer', async () => {
  const {peer} = synthetic();
  const target = address('chat.agent', 'create-agent');
  const invocation = '8a309889-7249-4dfa-a67c-6671c8601088';
  let writes = 0;
  peer.actions.once = async () => {
    writes++;
    return {state: 'accepted', invocation};
  };
  peer.actions.observe = async id => ({state: 'unknown', invocation: id});
  assert.deepEqual(await nativeAgentAction(peer, target, {name: 'Assistant'}), {state: 'unknown', invocation});
  assert.equal(writes, 1);
  peer.actions.observe = async () => ({state: 'succeeded', invocation: 'foreign'});
  await assert.rejects(nativeAgentAction(peer, target, {name: 'Assistant'}), {code: 'unanswered'});
  assert.equal(writes, 2);
});

test('creation uses the workspace governance action with only the explicitly requested name', async () => {
  const {peer, writes} = synthetic();
  const target = address('chat.agent', 'create-agent');
  const invocation = '8a309889-7249-4dfa-a67c-6671c8601088';
  const created = await nativeAgentAction(peer, target, {name: 'Assistant'}, {invocation});
  assert.equal(created.state, 'succeeded');
  assert.equal(created.output.value.agent, 'assistant');
  assert.equal(writes.length, 1);
  assert.deepEqual(writes[0][0], {provider: 'tilo.workspace', address: {
    resource: `workspace.permissions:${workspace}/agents`, action: 'create',
  }});
  assert.deepEqual(writes[0][1], {name: 'Assistant'});
  assert.equal(writes[0][2]?.invocation, invocation);
  const denied = {invocation, state: 'failed', error: {code: 'not_permitted', message: 'No grant'}};
  peer.actions.once = async () => denied;
  assert.deepEqual(await nativeAgentAction(peer, target, {name: 'Assistant'}, {invocation}), denied);
});

test('legacy cleanup, placement requests and unrelated app actions cannot mutate the roster', async () => {
  const {peer, writes, reads} = synthetic();
  for (const [verb, args] of [
    ['retire-agent', {agent: 'scout'}], ['set-agent-on-host', {agent: 'scout', on_host: true}],
    ['create-agent', {name: 'Scout', moderates: true}], ['create-agent', {name: '  '}],
  ]) {
    await assert.rejects(nativeAgentAction(peer, address('chat.agent', verb), args), {code: 'unknown_action'});
  }
  for (const target of [address('chat.messages'), address('chat.workspace', 'send'), {...address(), provider: 'another'}]) {
    assert.equal(await nativeAgentAction(peer, target), null);
  }
  assert.deepEqual(writes, []);
  assert.deepEqual(reads, []);
});
