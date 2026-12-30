// Por qué no llegó un envío, dicho para continuar la frase «No llegó: …».

import { t } from './core.js';
import { bytes, some } from './format.js';

const parsed = detail => {
  try {
    return JSON.parse(detail) ?? {};
  } catch {
    return {};
  }
};

/** Qué regla del servidor lo impidió: así se sabe qué cambiar. */
function broken({ rule, value }) {
  if (rule === 'kind') return t(`el servidor de la red no deja enviar archivos como ${value}`, `the network's server doesn't allow files like ${value}`);
  if (rule === 'size') return t(`el servidor de la red permite hasta ${bytes(value)} por envío`, `the network's server allows up to ${bytes(value)} per transfer`);
  if (rule === 'notMember') return t('el servidor de la red solo permite enviar a sus miembros', "the network's server only allows sending to its members");
  return t('las reglas del servidor no lo permiten', "the server's rules don't allow it");
}

/** `detail`: con una regla del servidor, cuál fue; si faltaron archivos, cuáles. `os`: el sistema del otro equipo, si se sabe. */
export const reason = (code, detail, os) => {
  const more = parsed(detail), lost = more.names?.length > 0 && some(more.names.map(name => `«${name}»`), 2, more.count), one = more.count === 1;
  // Un teléfono con la app cerrada está en la red, pero dormido.
  const asleep = os === 'android' && t('que abra Al Toque en su teléfono', 'ask them to open Al Toque on their phone');
  return {
    E_ACCEPT_TIMEOUT: t('nadie respondió a tiempo', 'nobody answered in time'),
    E_BAD_MANIFEST: t('el otro equipo no admite esos nombres de archivo', "the other device doesn't take those file names"),
    E_BLOCKED: asleep || t('puede que el firewall de su equipo no lo deje entrar', "the firewall on their device may be blocking it"),
    E_BUSY: t('el otro equipo tenía demasiado a la vez', 'the other device had too much going on'),
    E_CANCELLED: t('se canceló', 'it was cancelled'),
    E_DECLINED: t('no lo aceptaron', 'it was declined'),
    E_DISK_FULL: t('no quedaba espacio en el otro equipo', 'the other device was out of space'),
    E_GONE: t('ese archivo ya no está en su sitio', 'that file is no longer there'),
    E_HASH_MISMATCH: t('el archivo llegó dañado', 'the file arrived damaged'),
    E_IDENTITY_MISMATCH: t('el otro equipo no es quien decía ser', "the other device isn't who it said it was"),
    E_IO: t('no se pudo leer o guardar el archivo', "the file couldn't be read or saved"),
    E_NETWORK_PUBLIC: t('la red está marcada como pública', 'the network is set as public'),
    E_OUTDATED: t('su Al Toque es de una versión anterior y no admite tantos archivos: que lo actualice, o comprime la carpeta', "their Al Toque is an older version and can't take that many files: ask them to update, or zip the folder"),
    E_POLICY: t('el otro equipo no tiene a este entre sus contactos: vuelvan a conectarse', "this device isn't among the other one's contacts: connect again"),
    E_PROTOCOL: t('los dos equipos no se entendieron: actualicen Al Toque', "the devices didn't understand each other: update Al Toque on both"),
    E_RATE_LIMIT: t('demasiadas solicitudes seguidas', 'too many requests in a row'),
    E_RULES: broken(more),
    E_SKIPPED: t('ya había uno con ese nombre', 'there was already one with that name'),
    E_SOURCE_CHANGED: lost
      ? t(`${lost} ${one ? 'cambió' : 'cambiaron'} mientras se enviaba${one ? '' : 'n'}`, `${lost} changed while being sent`)
      : t('el archivo cambió mientras se enviaba', 'the file changed while it was being sent'),
    E_STOPPED: t('lo detuvo el administrador del servidor', "the server's admin stopped it"),
    E_TIMEOUT: t('se perdió la conexión', 'the connection was lost'),
    E_TOO_LARGE: t('son demasiados archivos para un solo envío: comprime la carpeta', 'too many files for one transfer: zip the folder'),
    E_UNREACHABLE: asleep || t('el otro equipo no responde', "the other device isn't answering"),
    E_UNREADABLE: lost && !one
      ? t(`no se pudieron leer ${lost}. Mira si siguen ahí o si están abiertos en otro programa`, `${lost} couldn't be read. Check that they're still there and not open in another app`)
      : t(`no se pudo leer ${lost || 'el archivo'}. Mira si sigue ahí o si está abierto en otro programa`, `${lost || 'the file'} couldn't be read. Check that it's still there and not open in another app`),
  }[code] || t(`algo falló (${code})`, `something failed (${code})`);
};
