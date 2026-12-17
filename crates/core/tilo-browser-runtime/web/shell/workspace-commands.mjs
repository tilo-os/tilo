import {NAME} from '../identity-actions.mjs';
import {fitDisplayName} from '../identity.mjs';
import {chooseDisplayName} from '../workspaces.mjs';
import {inviteWaitingPerson} from './tilolang-view.mjs';

const WAITING = {id: 'waiting', title: 'Waiting to join', subtitle: 'Invite editors from the wait list'};

export function workspaceCommands(needle, mayInvite) {
  return (mayInvite ? [NAME, WAITING] : [NAME]).filter(item =>
    `${item.title} ${item.subtitle}`.toLowerCase().includes(needle));
}

export function openWorkspaceCommand(doc, client, command) {
  const element = (tag, text = '', cls = '') => {
    const node = doc.createElement(tag);
    node.textContent = text;
    node.className = cls;
    return node;
  };
  const dialog = element('dialog', '', 'tilo-entry-card');
  dialog.style.margin = '0';
  dialog.style.color = 'var(--e-text, #e6e6e9)';
  dialog.setAttribute('aria-label', command.title);
  dialog.onclose = () => dialog.remove();
  const problem = element('p', '', 'tilo-entry-error');
  problem.setAttribute('role', 'alert');
  problem.hidden = true;
  const fail = message => {
    problem.textContent = message;
    problem.hidden = false;
  };
  const close = element('button', command.id === NAME.id ? 'Cancel' : 'Close');
  close.type = 'button';
  close.onclick = () => dialog.close();
  const actions = element('div', '', 'tilo-entry-actions');
  actions.append(close);
  const {peer} = client;

  if (command.id === NAME.id) {
    const form = element('form');
    form.style.display = 'contents';
    const label = element('label', command.title);
    const input = element('input');
    input.name = 'display-name';
    input.value = peer.displayName || '';
    input.required = true;
    input.autofocus = true;
    label.append(input);
    const save = element('button', 'Save', 'tilo-entry-primary');
    save.type = 'submit';
    actions.prepend(save);
    form.append(label, problem, actions);
    form.onsubmit = event => {
      event.preventDefault();
      const name = fitDisplayName(input.value);
      if (!name) return fail('Enter a name.');
      if (name !== input.value.trim()) return fail('Enter a shorter name using visible characters.');
      try {
        chooseDisplayName(peer.userPublicKey, name);
        peer.setDisplayName(name);
        peer.nameSelf(name);
        dialog.close();
      } catch {
        fail('Could not save your name on this device.');
      }
    };
    dialog.append(form);
  } else {
    dialog.classList.add('tilo-waiting');
    const note = element('p', 'Checking access…', 'tilo-waiting-note');
    const list = element('ul');
    dialog.append(element('h2', command.title), note, list, problem, actions);
    showRequests({dialog, client, note, list, element, fail}).catch(() => {
      note.remove();
      fail('Could not open the wait list. Check your connection and access.');
    });
  }
  doc.body.append(dialog);
  dialog.showModal();
  return dialog;
}

async function showRequests({dialog, client, note, list, element, fail}) {
  const {peer} = client;
  if (!await peer.membership.mayInvite()) {
    note.remove();
    return fail('You don’t have permission to invite people here.');
  }
  if (!dialog.open) return;
  const requests = await peer.membership.waitList();
  if (!dialog.open) return;
  note.textContent = `People you invite can edit ${client.workspaceName}.`;
  if (!requests.length) list.append(element('li', 'No one is waiting.', 'tilo-waiting-none'));
  for (const {contact, requestId, invitedAtMs} of requests) {
    const row = element('li');
    const who = element('div', '', 'tilo-waiting-who');
    const status = element('small');
    status.setAttribute('role', 'status');
    who.append(element('span', contact, 'tilo-waiting-contact'), status);
    const invite = element('button', invitedAtMs ? 'Invite again' : 'Invite');
    invite.setAttribute('aria-label', `${invite.textContent} ${contact}`);
    invite.onclick = () => sendInvitation(client, requestId, invite, status);
    row.append(who, invite);
    list.append(row);
  }
}

async function sendInvitation(client, requestId, invite, status) {
  invite.disabled = true;
  status.textContent = 'Sending…';
  try {
    const result = await inviteWaitingPerson(client, requestId);
    if (!invite.isConnected) return;
    if (result.sent) {
      status.className = 'tilo-waiting-sent';
      status.textContent = 'Invitation emailed';
      invite.remove();
    } else {
      status.textContent = 'Email unconfirmed. Share the link privately.';
      invite.textContent = 'Copy link';
      invite.removeAttribute('aria-label');
      invite.disabled = false;
      invite.onclick = () => copyInvitation(result.link, status);
    }
  } catch {
    status.textContent = 'Check pending invitations before trying again.';
    status.className = 'tilo-entry-error';
  }
}

async function copyInvitation(link, status) {
  try {
    await navigator.clipboard.writeText(link);
    status.textContent = 'Link copied';
  } catch {
    status.textContent = 'Clipboard access denied.';
  }
}
