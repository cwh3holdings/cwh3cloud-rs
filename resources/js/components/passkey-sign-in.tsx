import { router } from '@inertiajs/react';
import { Fingerprint } from 'lucide-react';
import { useEffect, useState } from 'react';

import { Button } from '@/components/ui/button';
import { isCancelled, passkeysSupported, usePasskey } from '@/lib/passkeys';

/**
 * A button that answers with a passkey instead of a password, with a divider under it. It shows
 * nothing in a browser without passkeys.
 */
export function PasskeySignIn({
    optionsUrl,
    submitUrl,
    label,
    busyLabel,
    separator,
}: {
    optionsUrl: string;
    submitUrl: string;
    label: string;
    busyLabel: string;
    separator: string;
}) {
    const [supported, setSupported] = useState(false);
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => setSupported(passkeysSupported()), []);

    if (!supported) {
        return null;
    }

    async function answer() {
        setBusy(true);
        setError(null);
        try {
            const credential = await usePasskey(optionsUrl);
            router.post(
                submitUrl,
                { credential },
                {
                    onError: (errors) => setError(errors.credential ?? 'That passkey wasn\u2019t accepted.'),
                    onFinish: () => setBusy(false),
                },
            );
        } catch (caught) {
            if (!isCancelled(caught)) {
                setError(caught instanceof Error ? caught.message : 'That passkey wasn\u2019t accepted.');
            }
            setBusy(false);
        }
    }

    return (
        <div>
            <div className="grid gap-2">
                <Button type="button" variant="outline" className="w-full" disabled={busy} onClick={answer}>
                    <Fingerprint />
                    {busy ? busyLabel : label}
                </Button>
                {error && <p className="text-center text-sm text-red-600 dark:text-red-400">{error}</p>}
            </div>
            <div className="relative my-6">
                <div className="absolute inset-0 flex items-center">
                    <div className="w-full border-t border-zinc-200 dark:border-zinc-700" />
                </div>
                <div className="relative flex justify-center text-xs uppercase">
                    <span className="bg-white px-2 text-zinc-500 dark:bg-zinc-900 dark:text-zinc-400">{separator}</span>
                </div>
            </div>
        </div>
    );
}
