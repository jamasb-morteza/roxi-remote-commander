import { usePage } from '@inertiajs/react';

import { toasts } from './toasts';

type Translations = { [key: string]: string | Translations };

// The package's own wording. An application overrides any of it under the same key in the
// translations it shares with every page...
const en = {
    ...toasts.en,
    'api-tokens.title': 'API tokens',
    'api-tokens.description':
        'Programs and devices sign in with a token instead of your password. Each acts as you, within its abilities, until it expires or you revoke it.',
    'api-tokens.empty': 'No tokens yet.',
    'api-tokens.new': 'New token',
    'api-tokens.create_title': 'New token',
    'api-tokens.create_description': 'Whoever holds the token acts as you. Give it only what the program needs.',
    'api-tokens.create': 'Create token',
    'api-tokens.cancel': 'Cancel',
    'api-tokens.name': 'Name',
    'api-tokens.name_hint': 'Where the token is used, such as “iPhone” or “Deployment”.',
    'api-tokens.lifetime': 'Expires after',
    'api-tokens.days_one': '1 day',
    'api-tokens.days_other': ':count days',
    'api-tokens.abilities': 'Abilities',
    'api-tokens.abilities_hint': 'What the token may be used for.',
    'api-tokens.no_abilities': 'none',
    'api-tokens.password': 'Your password',
    'api-tokens.shown_title': 'Your new token “:name”',
    'api-tokens.shown_hint': 'Copy it now: it is shown only once.',
    'api-tokens.copy': 'Copy token',
    'api-tokens.copied': 'Copied',
    'api-tokens.done': 'Done',
    'api-tokens.columns.name': 'Name',
    'api-tokens.columns.abilities': 'Abilities',
    'api-tokens.columns.last_used': 'Last used',
    'api-tokens.columns.expires': 'Expires',
    'api-tokens.columns.revoke': 'Revoke',
    'api-tokens.never_used': 'Never',
    'api-tokens.expired': 'Expired',
    'api-tokens.revoke': 'Revoke',
    'api-tokens.revoke_label': 'Revoke “:name”',
    'api-tokens.revoke_title': 'Revoke “:name”?',
    'api-tokens.revoke_description': 'Programs using it are signed out at once. This can’t be undone.',
    'api-tokens.revoke_all': 'Revoke all',
    'api-tokens.revoke_all_title': 'Revoke all tokens?',
    'api-tokens.revoke_all_description': 'Every program and device signed in with a token is signed out at once.',
} as const;

/** A text of the package, such as `api-tokens.title`. */
export type MessageKey = keyof typeof en;

const de: Record<MessageKey, string> = {
    ...toasts.de,
    'api-tokens.title': 'API-Tokens',
    'api-tokens.description':
        'Programme und Geräte melden sich mit einem Token statt mit deinem Passwort an. Jedes handelt als du, im Rahmen seiner Fähigkeiten, bis es abläuft oder du es widerrufst.',
    'api-tokens.empty': 'Noch keine Tokens.',
    'api-tokens.new': 'Neues Token',
    'api-tokens.create_title': 'Neues Token',
    'api-tokens.create_description': 'Wer das Token hat, handelt als du. Gib ihm nur, was das Programm braucht.',
    'api-tokens.create': 'Token erstellen',
    'api-tokens.cancel': 'Abbrechen',
    'api-tokens.name': 'Name',
    'api-tokens.name_hint': 'Wo das Token benutzt wird, etwa „iPhone“ oder „Deployment“.',
    'api-tokens.lifetime': 'Läuft ab nach',
    'api-tokens.days_one': '1 Tag',
    'api-tokens.days_other': ':count Tagen',
    'api-tokens.abilities': 'Fähigkeiten',
    'api-tokens.abilities_hint': 'Wofür das Token benutzt werden darf.',
    'api-tokens.no_abilities': 'keine',
    'api-tokens.password': 'Dein Passwort',
    'api-tokens.shown_title': 'Dein neues Token „:name“',
    'api-tokens.shown_hint': 'Kopiere es jetzt: Es wird nur einmal angezeigt.',
    'api-tokens.copy': 'Token kopieren',
    'api-tokens.copied': 'Kopiert',
    'api-tokens.done': 'Fertig',
    'api-tokens.columns.name': 'Name',
    'api-tokens.columns.abilities': 'Fähigkeiten',
    'api-tokens.columns.last_used': 'Zuletzt benutzt',
    'api-tokens.columns.expires': 'Läuft ab',
    'api-tokens.columns.revoke': 'Widerrufen',
    'api-tokens.never_used': 'Nie',
    'api-tokens.expired': 'Abgelaufen',
    'api-tokens.revoke': 'Widerrufen',
    'api-tokens.revoke_label': '„:name“ widerrufen',
    'api-tokens.revoke_title': '„:name“ widerrufen?',
    'api-tokens.revoke_description':
        'Programme, die es benutzen, werden sofort abgemeldet. Das lässt sich nicht rückgängig machen.',
    'api-tokens.revoke_all': 'Alle widerrufen',
    'api-tokens.revoke_all_title': 'Alle Tokens widerrufen?',
    'api-tokens.revoke_all_description':
        'Alle Programme und Geräte, die mit einem Token angemeldet sind, werden sofort abgemeldet.',
};

export const messages: Record<string, Record<MessageKey, string>> = { en, de };

function shared(translations: Translations | undefined, key: string): string | undefined {
    let found: string | Translations | undefined = translations;

    for (const segment of key.split('.')) {
        found = typeof found === 'object' ? found[segment] : undefined;
    }

    return typeof found === 'string' ? found : undefined;
}

export function useTranslation() {
    const { locale, translations } = usePage<{ locale?: string; translations?: Translations }>().props;
    const language = locale?.split('-')[0] ?? 'en';

    return {
        locale: language,
        t: (key: MessageKey, replace: Record<string, string | number> = {}) =>
            Object.entries(replace).reduce(
                (result, [name, value]) => result.replaceAll(`:${name}`, String(value)),
                shared(translations, key) ?? (messages[language] ?? en)[key],
            ),
        // An application declares its abilities with a label that is either the text itself or the key of its
        // translation...
        label: (label: string) => shared(translations, label) ?? label,
    };
}
