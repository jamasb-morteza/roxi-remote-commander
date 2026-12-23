import { router, setLayoutProps, useForm, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import {
    Field,
    FieldContent,
    FieldDescription,
    FieldError,
    FieldLabel,
    FieldLegend,
    FieldSet,
} from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { RadioGroup, RadioGroupItem } from '@/components/ui/radio-group';

import {
    ConfirmDialog,
    CopyButton,
    FormActions,
    FormSection,
    PageHeader,
    PasswordField,
} from '../../../../vendor/api-tokens/frame';
import { useTranslation } from '../../../../vendor/api-tokens/i18n';
import { type ApiTokensTableColumn, useDataTable } from '../../../../vendor/api-tokens/ui';

/** An ability a token may be given, as the application declares it; only those the user may give. */
interface Ability {
    name: string;
    label: string;
    preselected: boolean;
}

interface Token {
    id: number;
    name: string;
    abilities: { name: string; label: string | null }[];
    created_at: string;
    last_used_at: string | null;
    expires_at: string;
    expired: boolean;
    /** Where to revoke it. */
    revoke: string;
}

interface IndexProps {
    tokens: Token[];
    abilities: Ability[];
    /** The lifetimes offered, in days. */
    lifetimes: number[];
    /** The lifetime chosen unless the user picks another. */
    lifetime: number;
    store: string;
    revoke_all: string;
}

/** The new token, which the page flashes as `api_token` after making it. */
interface Shown {
    name: string;
    plain_text_token: string;
}

export default function Index({ tokens, abilities, lifetimes, lifetime, store, revoke_all }: IndexProps) {
    const { t } = useTranslation();
    const page = usePage() as { url: string; flash?: { api_token?: Shown } };
    const [creating, setCreating] = useState(false);
    const [revokingAll, setRevokingAll] = useState(false);
    const [processing, setProcessing] = useState(false);
    const [seen, setSeen] = useState<Token[]>();
    // Shown on the page its creation led to, until its holder says they have it...
    const shown = seen !== tokens ? page.flash?.api_token : undefined;
    const title = t('api-tokens.title');

    useEffect(() => {
        setLayoutProps({ breadcrumbs: [{ title, href: page.url }] });
    }, [title, page.url]);

    return (
        <>
            <PageHeader
                title={title}
                description={t('api-tokens.description')}
                actions={
                    <>
                        {tokens.length > 0 && (
                            <Button variant="outline" onClick={() => setRevokingAll(true)}>
                                {t('api-tokens.revoke_all')}
                            </Button>
                        )}
                        <Button onClick={() => setCreating(true)}>{t('api-tokens.new')}</Button>
                    </>
                }
            />

            {shown && (
                <FormSection title={t('api-tokens.shown_title', { name: shown.name })}>
                    <FieldDescription>{t('api-tokens.shown_hint')}</FieldDescription>
                    <code className="rounded-md bg-muted p-4 font-mono text-sm break-all">
                        {shown.plain_text_token}
                    </code>
                    <FormActions>
                        <CopyButton text={shown.plain_text_token} label={t('api-tokens.copy')} />
                        <Button type="button" onClick={() => setSeen(tokens)}>
                            {t('api-tokens.done')}
                        </Button>
                    </FormActions>
                </FormSection>
            )}

            <TokenList tokens={tokens} />

            <CreateDialog
                abilities={abilities}
                lifetimes={lifetimes}
                lifetime={lifetime}
                store={store}
                open={creating}
                onClose={() => setCreating(false)}
            />

            <ConfirmDialog
                open={revokingAll}
                title={t('api-tokens.revoke_all_title')}
                description={t('api-tokens.revoke_all_description')}
                cancel={t('api-tokens.cancel')}
                confirm={t('api-tokens.revoke_all')}
                destructive
                ready
                processing={processing}
                onCancel={() => setRevokingAll(false)}
                onConfirm={() =>
                    router.delete(revoke_all, {
                        preserveScroll: true,
                        onStart: () => setProcessing(true),
                        onFinish: () => {
                            setProcessing(false);
                            setRevokingAll(false);
                        },
                    })
                }
            />
        </>
    );
}

function TokenList({ tokens }: { tokens: Token[] }) {
    const DataTable = useDataTable();
    const { t, label, locale } = useTranslation();
    const [revoking, setRevoking] = useState<Token | null>(null);
    const [processing, setProcessing] = useState(false);
    const date = (at: string) => new Date(at).toLocaleDateString(locale);

    const columns: ApiTokensTableColumn<Token>[] = [
        {
            id: 'name',
            header: t('api-tokens.columns.name'),
            cell: (token) => (
                <div className="flex min-w-32 flex-wrap items-center gap-2">
                    <span className="font-medium break-all">{token.name}</span>
                    {token.expired && <Badge variant="destructive">{t('api-tokens.expired')}</Badge>}
                </div>
            ),
        },
        {
            id: 'abilities',
            header: t('api-tokens.columns.abilities'),
            showFrom: 'md',
            cell: (token) =>
                token.abilities.length === 0 ? (
                    <span className="text-muted-foreground">{t('api-tokens.no_abilities')}</span>
                ) : (
                    <div className="flex flex-wrap gap-1.5">
                        {token.abilities.map((ability) => (
                            <Badge key={ability.name} variant="outline">
                                {ability.label ? label(ability.label) : ability.name}
                            </Badge>
                        ))}
                    </div>
                ),
        },
        {
            id: 'last_used',
            header: t('api-tokens.columns.last_used'),
            showFrom: 'sm',
            cell: (token) => (token.last_used_at ? date(token.last_used_at) : t('api-tokens.never_used')),
        },
        {
            id: 'expires',
            header: t('api-tokens.columns.expires'),
            showFrom: 'lg',
            cell: (token) => date(token.expires_at),
        },
        {
            id: 'revoke',
            header: t('api-tokens.columns.revoke'),
            hideable: false,
            className: 'text-right',
            cell: (token) => (
                <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    aria-label={t('api-tokens.revoke_label', { name: token.name })}
                    onClick={() => setRevoking(token)}
                >
                    {t('api-tokens.revoke')}
                </Button>
            ),
        },
    ];

    return (
        <>
            <DataTable
                id="api-tokens"
                label={t('api-tokens.title')}
                columns={columns}
                rows={tokens}
                rowKey={(token) => token.id}
                empty={t('api-tokens.empty')}
            />
            <ConfirmDialog
                open={revoking !== null}
                title={t('api-tokens.revoke_title', { name: revoking?.name ?? '' })}
                description={t('api-tokens.revoke_description')}
                cancel={t('api-tokens.cancel')}
                confirm={t('api-tokens.revoke')}
                destructive
                ready
                processing={processing}
                onCancel={() => setRevoking(null)}
                onConfirm={() =>
                    revoking &&
                    router.delete(revoking.revoke, {
                        preserveScroll: true,
                        onStart: () => setProcessing(true),
                        onFinish: () => {
                            setProcessing(false);
                            setRevoking(null);
                        },
                    })
                }
            />
        </>
    );
}

function CreateDialog({
    abilities,
    lifetimes,
    lifetime,
    store,
    open,
    onClose,
}: {
    abilities: Ability[];
    lifetimes: number[];
    lifetime: number;
    store: string;
    open: boolean;
    onClose: () => void;
}) {
    const { t, label } = useTranslation();
    const form = useForm({
        name: '',
        expires_in_days: lifetime,
        abilities: abilities.filter(({ preselected }) => preselected).map(({ name }) => name),
        current_password: '',
    });

    function close() {
        form.reset();
        form.clearErrors();
        onClose();
    }

    function toggle(ability: string, checked: boolean) {
        form.setData(
            'abilities',
            checked ? [...form.data.abilities, ability] : form.data.abilities.filter((name) => name !== ability),
        );
    }

    return (
        <ConfirmDialog
            open={open}
            title={t('api-tokens.create_title')}
            description={t('api-tokens.create_description')}
            cancel={t('api-tokens.cancel')}
            confirm={t('api-tokens.create')}
            ready={form.data.name.trim() !== '' && form.data.current_password !== ''}
            processing={form.processing}
            onCancel={close}
            onConfirm={() =>
                form.post(store, {
                    preserveScroll: true,
                    onSuccess: close,
                    onError: () => form.reset('current_password'),
                })
            }
        >
            <Field data-invalid={form.errors.name ? true : undefined}>
                <FieldLabel htmlFor="api_token_name">{t('api-tokens.name')}</FieldLabel>
                <Input
                    id="api_token_name"
                    required
                    maxLength={255}
                    value={form.data.name}
                    onChange={(event) => form.setData('name', event.target.value)}
                    aria-invalid={form.errors.name ? true : undefined}
                />
                <FieldDescription>{t('api-tokens.name_hint')}</FieldDescription>
                <FieldError>{form.errors.name}</FieldError>
            </Field>
            <FieldSet data-invalid={form.errors.expires_in_days ? true : undefined}>
                <FieldLegend variant="label">{t('api-tokens.lifetime')}</FieldLegend>
                <RadioGroup
                    value={String(form.data.expires_in_days)}
                    onValueChange={(value) => form.setData('expires_in_days', Number(value))}
                    className="flex flex-wrap gap-x-6 gap-y-3"
                >
                    {lifetimes.map((days) => (
                        <Label key={days} className="font-normal">
                            <RadioGroupItem value={String(days)} />
                            {t(days === 1 ? 'api-tokens.days_one' : 'api-tokens.days_other', { count: days })}
                        </Label>
                    ))}
                </RadioGroup>
                <FieldError>{form.errors.expires_in_days}</FieldError>
            </FieldSet>
            {abilities.length > 0 && (
                <FieldSet data-invalid={form.errors.abilities ? true : undefined}>
                    <FieldLegend variant="label">{t('api-tokens.abilities')}</FieldLegend>
                    <FieldDescription>{t('api-tokens.abilities_hint')}</FieldDescription>
                    {abilities.map((ability) => (
                        <Field key={ability.name} orientation="horizontal">
                            <Checkbox
                                id={`api_token_ability_${ability.name}`}
                                checked={form.data.abilities.includes(ability.name)}
                                onCheckedChange={(checked) => toggle(ability.name, checked === true)}
                            />
                            <FieldContent>
                                <FieldLabel htmlFor={`api_token_ability_${ability.name}`} className="font-normal">
                                    {label(ability.label)}
                                </FieldLabel>
                            </FieldContent>
                        </Field>
                    ))}
                    <FieldError>{form.errors.abilities}</FieldError>
                </FieldSet>
            )}
            <PasswordField
                id="api_token_password"
                label={t('api-tokens.password')}
                value={form.data.current_password}
                onChange={(value) => form.setData('current_password', value)}
                error={form.errors.current_password}
            />
        </ConfirmDialog>
    );
}
