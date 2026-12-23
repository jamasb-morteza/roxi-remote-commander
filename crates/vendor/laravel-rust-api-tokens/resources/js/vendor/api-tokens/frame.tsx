import { Head } from '@inertiajs/react';
import { type FormEvent, type ReactNode, useId, useState } from 'react';

import { Button } from '@/components/ui/button';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';

import { useTranslation } from './i18n';

// The frame of the package's pages and sections: a header across the full width, form sections with their
// title and explanation on the left and the fields on the right, and the few pieces they share...
export function PageHeader({
    title,
    description,
    actions,
}: {
    title: string;
    description?: string;
    actions?: ReactNode;
}) {
    return (
        <header className="flex flex-wrap items-end justify-between gap-4">
            <Head title={title} />
            <div className="grid gap-1">
                <h1 className="text-xl font-semibold">{title}</h1>
                {description && <p className="text-sm text-muted-foreground">{description}</p>}
            </div>
            {actions && <div className="flex items-center gap-2">{actions}</div>}
        </header>
    );
}

export function FormSection({
    id: anchor,
    title,
    description,
    children,
}: {
    id?: string;
    title: string;
    description?: string;
    children: ReactNode;
}) {
    const id = useId();

    return (
        <section
            id={anchor}
            aria-labelledby={id}
            className="grid gap-x-10 gap-y-4 border-t pt-8 md:grid-cols-[minmax(0,1fr)_minmax(0,2fr)]"
        >
            <div className="grid content-start gap-1">
                <h2 id={id} className="text-base font-medium">
                    {title}
                </h2>
                {description && <FieldDescription>{description}</FieldDescription>}
            </div>
            <FieldGroup>{children}</FieldGroup>
        </section>
    );
}

export function FormActions({ children }: { children: ReactNode }) {
    return <div className="flex flex-wrap items-center justify-end gap-3">{children}</div>;
}

// Asks before a change, as a form of its own so Enter confirms. The dialog renders in a portal, yet React
// bubbles its submit along the component tree to any form the dialog sits in, so it stops there...
export function ConfirmDialog({
    open,
    title,
    description,
    cancel,
    confirm,
    destructive = false,
    ready,
    processing,
    onCancel,
    onConfirm,
    children,
}: {
    open: boolean;
    title: string;
    description: string;
    cancel: string;
    confirm: string;
    destructive?: boolean;
    ready: boolean;
    processing: boolean;
    onCancel: () => void;
    onConfirm: () => void;
    children?: ReactNode;
}) {
    function submit(event: FormEvent) {
        event.preventDefault();
        event.stopPropagation();
        onConfirm();
    }

    return (
        <Dialog open={open} onOpenChange={(isOpen) => !isOpen && !processing && onCancel()}>
            <DialogContent>
                <form onSubmit={submit} className="grid gap-6">
                    <DialogHeader>
                        <DialogTitle>{title}</DialogTitle>
                        <DialogDescription>{description}</DialogDescription>
                    </DialogHeader>
                    {children}
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={onCancel}>
                            {cancel}
                        </Button>
                        <Button
                            type="submit"
                            variant={destructive ? 'destructive' : 'default'}
                            disabled={processing || !ready}
                        >
                            {confirm}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}

// The own password, asked again before a token is made...
export function PasswordField({
    id,
    label,
    value,
    onChange,
    error,
}: {
    id: string;
    label: string;
    value: string;
    onChange: (value: string) => void;
    error?: string;
}) {
    return (
        <Field data-invalid={error ? true : undefined}>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <Input
                id={id}
                type="password"
                autoComplete="current-password"
                required
                value={value}
                onChange={(event) => onChange(event.target.value)}
                aria-invalid={error ? true : undefined}
            />
            <FieldError>{error}</FieldError>
        </Field>
    );
}

// Copies a text and says so on the button itself, so the package needs no toaster of its own...
export function CopyButton({ text, label }: { text: string; label: string }) {
    const { t } = useTranslation();
    const [copied, setCopied] = useState(false);

    return (
        <Button
            type="button"
            variant="outline"
            onClick={() =>
                void navigator.clipboard.writeText(text).then(
                    () => setCopied(true),
                    () => setCopied(false),
                )
            }
            onBlur={() => setCopied(false)}
        >
            {copied ? t('api-tokens.copied') : label}
        </Button>
    );
}
