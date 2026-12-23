// The wording of the toasts the package flashes after a change. A toast shows on whichever page the change leads to,
// so an application loads these few texts with every page; the rest of the wording comes with the package's page.
const en = {
    'api-tokens.created': 'Token created.',
    'api-tokens.revoked': 'Token revoked.',
    'api-tokens.all_revoked': 'All tokens revoked.',
};

export type ToastKey = keyof typeof en;

const de: Record<ToastKey, string> = {
    'api-tokens.created': 'Token erstellt.',
    'api-tokens.revoked': 'Token widerrufen.',
    'api-tokens.all_revoked': 'Alle Tokens widerrufen.',
};

export const toasts: Record<string, Record<ToastKey, string>> = { en, de };
