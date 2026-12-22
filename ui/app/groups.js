// Los grupos: para mandar lo mismo a varias personas de una vez.

import { html, t, useState } from '/comun/core.js';
import { plural } from '/comun/format.js';
import { Button, Check, Field, Sheet, confirm, prompt } from '/comun/widgets.js';
import { call, people, tell } from './bridge.js';
import { choose } from './contact.js';
import { Face, companions, isOnline } from './who.js';

export const memberCount = amount => plural(amount, t('persona', 'person'), t('personas', 'people'));

export const makeGroup = members =>
  prompt({
    title: t('Hacer un grupo', 'Make a group'),
    label: t(`Con ${memberCount(members.length)}. Luego podrás enviarles todo de una vez.`, `With ${memberCount(members.length)}. Then you can send to all of them at once.`),
    placeholder: t('Taller, Contabilidad…', 'Workshop, Accounting…'),
    action: t('Crear', 'Create'),
    save: name => call('save_group', { name, members }),
  });

/** El grupo por dentro: quiénes están y qué hacer con él. */
export function GroupSheet({ group, onSend, close }) {
  const team = companions(people.use().list);
  const [name, setName] = useState(group.name), [members, setMembers] = useState(group.members.filter(id => team.some(p => p.deviceId === id)));
  const changed = name.trim() !== group.name || members.join() !== group.members.join();
  const save = async () => (!changed || !!(await tell('save_group', { id: group.id, name, members })));
  const remove = async () => {
    const sure = await confirm({ title: t(`¿Borrar el grupo ${group.name}?`, `Delete the group ${group.name}?`), text: t('Las personas siguen siendo tus compañeros.', 'The people stay in your contacts.'), action: t('Borrar', 'Delete') });
    if (sure && (await tell('remove_group', { id: group.id }))) close();
  };
  return html`<${Sheet} title=${group.name} onClose=${async () => (await save()) && close()}>
    <${Field} label=${t('Nombre', 'Name')}><input value=${name} maxlength="40" onInput=${e => setName(e.currentTarget.value)} /><//>
    <ul class="members">${team.map(
      person => html`<li key=${person.deviceId}><label>
        <${Face} person=${person} size="34" asleep=${!isOnline(person)} /><span class="grow ellipsis">${person.name}</span>
        <${Check} checked=${members.includes(person.deviceId)} label=${person.name}
          onChange=${on => setMembers(now => (on ? [...now, person.deviceId] : now.filter(id => id !== person.deviceId)))} />
      </label></li>`,
    )}</ul>
    <footer class="sheet-actions">
      <${Button} kind="quiet" icon="trash" aria-label=${t('Borrar el grupo', 'Delete the group')} onClick=${remove} />
      <span class="grow" />
      <${Button} kind="primary" icon="send" data-focus disabled=${!members.length} onClick=${async () => {
        if (await save()) close();
        onSend(members);
      }}>${t('Enviar archivos', 'Send files')}<//>
    </footer>
  <//>`;
}
