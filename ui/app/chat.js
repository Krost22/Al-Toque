// Un chat fijado: una conversación en su propia ventanita, siempre a la vista.

import { html, mount, useEffect, useState } from '/comun/core.js';
import { MenuHost, Safe, Toasts } from '/comun/widgets.js';
import { call, me, start } from './bridge.js';
import { Conversation } from './conversation.js';
import { acceptDrops } from './drop.js';
import { place } from './route.js';

const COLLAPSED = 70;

function Pinned() {
  const language = me.use().settings.language, [peer] = place();
  const [collapsed, setCollapsed] = useState(innerHeight < COLLAPSED);
  useEffect(() => acceptDrops(paths => call('send', { to: [peer], paths })), []);
  const collapse = () => {
    setCollapsed(!collapsed);
    call('collapse', { peer, on: !collapsed });
  };
  return html`<${Safe} key=${language}><div class="window pinned">
    <${Conversation} peer=${peer} pinned collapsed=${collapsed} onCollapse=${collapse} onBack=${() => call('unpin', { peer })} />
  </div><${Toasts} /><${MenuHost} /><//>`;
}

start(['me', 'people', 'transfers'], () => mount(html`<${Pinned} />`));
