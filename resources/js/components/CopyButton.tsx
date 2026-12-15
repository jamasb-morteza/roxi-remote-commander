import { useState } from 'react';
import { Check, Copy } from 'lucide-react';
import { toast } from '@ui-sdk/react/toast';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

export function CopyButton({
    value,
    label = 'Copy',
    copiedLabel = 'Copied',
    toastMessage,
    size = 'sm',
    variant = 'outline',
    className,
}: {
    value: string;
    label?: string;
    copiedLabel?: string;
    toastMessage?: string;
    size?: 'sm' | 'default' | 'icon';
    variant?: 'outline' | 'secondary' | 'ghost';
    className?: string;
}) {
    const [copied, setCopied] = useState(false);

    const handleCopy = async () => {
        try {
            await navigator.clipboard.writeText(value);
        } catch {
            const area = document.createElement('textarea');
            area.value = value;
            area.style.position = 'fixed';
            area.style.opacity = '0';
            document.body.appendChild(area);
            area.select();
            document.execCommand('copy');
            document.body.removeChild(area);
        }
        setCopied(true);
        toast.success(toastMessage ?? `${copiedLabel} to clipboard`);
        window.setTimeout(() => setCopied(false), 1800);
    };

    return (
        <Button
            type="button"
            size={size}
            variant={variant}
            onClick={() => void handleCopy()}
            className={cn('gap-1.5', className)}
            title={copied ? copiedLabel : label}
        >
            {copied ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
            {size !== 'icon' && <span>{copied ? copiedLabel : label}</span>}
        </Button>
    );
}
