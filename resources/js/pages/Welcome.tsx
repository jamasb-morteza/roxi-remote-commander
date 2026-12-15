import { Head, Link } from '@inertiajs/react';
import { ShieldCheck } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';

import laravel from '../../images/laravel.svg';
import sky from '../../images/sky.webp';

interface Props {
    laravelVersion: string;
    registrationOpen: boolean;
}

const docs = 'https://laravel.com/rust/docs';

export default function Welcome({ laravelVersion, registrationOpen }: Props) {
    return (
        <>
            <div className="relative flex min-h-screen flex-col items-center justify-center overflow-hidden bg-white text-[#706f6c]">
                <Head title="Roxi Remote Commander" />
                <Terrain />
                <main className="relative z-10 rounded-2xl border bg-white/90 p-8 text-center shadow-sm backdrop-blur-md mx-5 max-w-lg">
                    <ShieldCheck className="mx-auto mb-4 size-10 text-zinc-900" />
                    <h1 className="text-3xl font-semibold text-zinc-900">Roxi Remote Commander</h1>
                    <p className="mt-3 text-sm text-zinc-600">
                        A secure workspace for your devices and AI-assisted operations.
                    </p>
                    <div className="mt-6 flex flex-wrap justify-center gap-3">
                        <Link className="rounded-md bg-zinc-900 px-4 py-2 text-sm text-white" href="/login">
                            Sign in
                        </Link>
                        {registrationOpen && (
                            <Link className="rounded-md border px-4 py-2 text-sm text-zinc-900" href="/register">
                                Create account
                            </Link>
                        )}
                        <Link className="rounded-md border bg-white px-4 py-2 text-sm text-zinc-900" href="/docs">
                            Docs
                        </Link>
                    </div>
                </main>

                <footer className="absolute inset-x-0 bottom-6 flex items-center justify-center gap-4">
                    <img
                        src={laravel}
                        alt="Laravel"
                        title={`Laravel for Rust v${laravelVersion}`}
                        className="h-6 w-auto opacity-65"
                    />
                    <Link
                        href="/docs"
                        className="font-medium text-zinc-500 underline decoration-zinc-500/30 underline-offset-4 transition hover:decoration-zinc-500 text-[11px]"
                    >
                        Roxi Commander Docs
                    </Link>
                    <a
                        href={docs}
                        target="_blank"
                        className="font-medium text-zinc-400 underline decoration-zinc-500/30 underline-offset-4 transition hover:decoration-zinc-500 text-[11px]"
                    >
                        Laravel Rust
                    </a>
                </footer>
            </div>
        </>
    );
}

/** Draws the WebGPU terrain, keeping the sky image for browsers without WebGPU. */
function Terrain() {
    const canvas = useRef<HTMLCanvasElement>(null);
    const [rendering, setRendering] = useState(false);

    useEffect(() => {
        let stop: (() => void) | undefined;
        let cancelled = false;

        import('../welcome/terrain')
            .then(({ renderTerrain }) => {
                if (cancelled || !canvas.current) return;
                return renderTerrain(canvas.current);
            })
            .then((dispose) => {
                if (!dispose) return;
                if (cancelled) return dispose();
                stop = dispose;
                setRendering(true);
            })
            .catch(() => undefined);

        return () => {
            cancelled = true;
            stop?.();
        };
    }, []);

    return (
        <>
            {!rendering && (
                <div
                    className="absolute inset-0 bg-cover bg-top bg-no-repeat opacity-20"
                    style={{ backgroundImage: `url(${sky})` }}
                />
            )}
            <canvas ref={canvas} aria-hidden className="pointer-events-none absolute inset-0 size-full" />
        </>
    );
}
