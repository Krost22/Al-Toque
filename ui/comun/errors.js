// Por qué no llegó un envío, dicho para continuar la frase «No llegó: …».

import { t } from './core.js';

export const reason = code =>
  ({
    E_ACCEPT_TIMEOUT: t('nadie respondió a tiempo', 'nobody answered in time'),
    E_BUSY: t('el otro equipo tenía demasiado a la vez', 'the other device had too much going on'),
    E_CANCELLED: t('se canceló', 'it was cancelled'),
    E_DECLINED: t('no lo aceptaron', 'it was declined'),
    E_DISK_FULL: t('no quedaba espacio en el otro equipo', 'the other device was out of space'),
    E_GONE: t('el archivo ya no estaba', 'the file was gone'),
    E_HASH_MISMATCH: t('el archivo llegó dañado', 'the file arrived damaged'),
    E_IDENTITY_MISMATCH: t('el otro equipo no es quien decía ser', "the other device isn't who it said it was"),
    E_IO: t('no se pudo leer o guardar el archivo', "the file couldn't be read or saved"),
    E_NETWORK_PUBLIC: t('la red está marcada como pública', 'the network is set as public'),
    E_POLICY: t('el otro equipo no recibe de este', "the other device doesn't accept from this one"),
    E_RATE_LIMIT: t('demasiadas solicitudes seguidas', 'too many requests in a row'),
    E_RULES: t('las reglas del servidor no lo permiten', "the server's rules don't allow it"),
    E_SOURCE_CHANGED: t('el archivo cambió mientras se enviaba', 'the file changed while it was being sent'),
    E_TIMEOUT: t('se perdió la conexión', 'the connection was lost'),
    E_TOO_LARGE: t('el nombre o el envío era demasiado grande', 'the name or the transfer was too large'),
    E_UNREACHABLE: t('el otro equipo no responde', "the other device isn't answering"),
  })[code] || t(`algo falló (${code})`, `something failed (${code})`);
