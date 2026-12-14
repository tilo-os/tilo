// The installed Assistant asks Chat for a person's agents. The workspace now
// keeps that roster and admits its writes through its own governance actions.
import {settledAction} from './native-actions.mjs';

const WORKSPACE = 'tilo.workspace';
const AGENT_RECORD = 'derived:tilo.workspace.agent@tab:0000000000000000';
const MEMBERS = 'workspace/members';
const unavailable = () => Object.assign(new Error('The workspace is still loading its agents.'), {code: 'unavailable'});
const unknown = () => Object.assign(new Error('This agent action is unavailable.'), {code: 'unknown_action'});
const object = value => value !== null && typeof value === 'object' && !Array.isArray(value);

function pick(row, names) {
  if (!object(row)) throw unavailable();
  return Object.fromEntries(names.filter(name => Object.hasOwn(row, name)).map(name => [name, row[name]]));
}

// ResourceReadings distinguishes an absent document from one that has not
// arrived. Treating the latter as an empty roster would cause automatic creation.
async function recordOf(peer, record, check) {
  if (typeof peer.actions?.read !== 'function') throw unavailable();
  const reading = await peer.actions.read(WORKSPACE, record);
  check();
  const rows = reading?.records;
  if (!Array.isArray(rows) || rows.length !== 1) throw unavailable();
  const [row] = rows;
  if (!row || row.arriving || (row.record !== undefined && row.record !== record)) throw unavailable();
  if (row.absent === true && row.value == null) return null;
  if (row.absent || !object(row.value)) throw unavailable();
  return row.value;
}

// Select only what the native client consumes. In particular, runs_on can
// contain a pending enrollment ticket or a certificate, neither of which
// belongs in the chat roster.
function agentRows(roster, person) {
  if (roster === null) return [];
  const list = roster.agents;
  if (!object(list) && !Array.isArray(list)) throw unavailable();
  const agents = [];
  const ids = new Set();
  for (const [key, row] of Object.entries(list)) {
    if (!object(row) || typeof row.acts_for !== 'string' || !row.acts_for) throw unavailable();
    if (row.acts_for !== person) continue;
    const id = row.id ?? (Array.isArray(list) ? null : key);
    if (typeof id !== 'string' || !id || (!Array.isArray(list) && id !== key) || ids.has(id)) throw unavailable();
    ids.add(id);
    // The record omits the default AgentState.Active. A new or malformed
    // variant must never promote a suspended agent to the active assistant.
    const state = row.state === undefined ? 'active' : (row.state?.$variant ?? row.state);
    if (!['active', 'retired', 'paused'].includes(state)) throw unavailable();
    const agent = {
      id, item: `chat.agent/agents/${id}`, keeper: {person}, state,
      ...pick(row, ['name', 'created_at', 'model', 'mcp_client', 'spend_limit_micros']),
    };
    if (row.spent != null) agent.spent = pick(row.spent, ['day', 'cost_micros']);
    if (row.sub != null) {
      const sub = row.sub;
      agent.sub = pick(sub, ['started_by', 'role', 'task', 'stands', 'since', 'conversation', 'produced']);
      if (sub.coding != null) {
        agent.sub.coding = pick(sub.coding, ['harness_name', 'repository', 'directory', 'spent_micros']);
      }
    }
    agents.push(agent);
  }
  return agents;
}

/** Answer the native Chat roster and identity reads through this admitted
 * peer. Null lets the next adapter handle a different resource. */
export async function nativeAgentAction(peer, target, args, options) {
  if (!['record:so.tilo.chat:', 'so.tilo.chat'].includes(target?.provider)) return null;
  const {resource, action} = target?.address ?? {};
  if (typeof resource !== 'string') return null;
  const agent = /^chat\.agent\/agents\/([^/]+)$/.exec(resource)?.[1];
  const identity = /^chat\.workspace\/people\/([^/]+)$/.exec(resource)?.[1];
  if (resource !== 'chat.agent' && !agent && !identity) return null;
  const {workspace, userPublicKey: person} = peer;
  const check = () => {
    if (typeof person !== 'string' || !person || typeof workspace !== 'string' || !workspace ||
        peer.userPublicKey !== person || peer.workspace !== workspace) throw unavailable();
  };
  check();
  if (action === 'read' && (args == null || (object(args) && Object.keys(args).length === 0))) {
    let value;
    if (identity) {
      if (identity !== person) throw unknown();
      const members = await recordOf(peer, MEMBERS, check);
      const own = Array.isArray(members?.people) && members.people.find(row => row?.actor?.member?.person === person);
      if (!own || own.removed) throw unavailable();
      value = {id: {person}, ...(typeof own.name === 'string' ? {name: own.name} : {})};
    } else {
      const agents = agentRows(await recordOf(peer, AGENT_RECORD, check), person);
      value = agent ? agents.find(row => row.id === agent) : {kind: 'chat.agent', agents};
      if (!value) throw unknown();
    }
    check();
    return {state: 'succeeded', output: {value, resources: []}};
  }
  // A legacy client also tries to retire apparent duplicates by name and
  // to change the device that works an agent. Neither is consent to remove
  // a workspace member or approve a device key.
  if (resource !== 'chat.agent' || action !== 'create-agent' || !object(args) ||
      typeof args.name !== 'string' || !args.name.trim() || Object.keys(args).length !== 1) throw unknown();
  const answer = await settledAction(peer, {
    provider: WORKSPACE,
    address: {resource: `workspace.permissions:${workspace}/agents`, action: 'create'},
  }, {name: args.name}, options);
  check();
  return answer;
}
