import { router } from '@inertiajs/react';
import { KeyRound } from 'lucide-react';
import { useEffect, useState } from 'react';

import { FormField } from '@/components/form-field';
import { Heading, Subheading, Text } from '@/components/typography';
import {
    AlertDialog,
    AlertDialogAction,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
    AlertDialogTrigger,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { createPasskey, defaultPasskeyName, isCancelled, passkeysSupported } from '@/lib/passkeys';
import { timeAgo } from '@/lib/time';

export interface PasskeyRow {
    id: number;
    name: string;
    last_used_at: string | null;
    created_at: string;
}

/**
 * The Passkeys section of the security settings: the user's passkeys, removing one, and adding
 * one from this browser.
 */
export function PasskeysSection({ passkeys, available }: { passkeys: PasskeyRow[]; available: boolean }) {
    const [supported, setSupported] = useState(true);
    const [adding, setAdding] = useState(false);
    const [name, setName] = useState('');
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => setSupported(passkeysSupported()), []);

    function startAdding() {
        setName(defaultPasskeyName());
        setError(null);
        setAdding(true);
    }

    async function register() {
        setBusy(true);
        setError(null);
        try {
            const credential = await createPasskey('/settings/passkeys/options');
            router.post(
                '/settings/passkeys',
                { name, credential },
                {
                    onSuccess: () => setAdding(false),
                    onError: (errors) => setError(errors.name ?? errors.credential ?? 'The passkey wasn\u2019t added.'),
                    onFinish: () => setBusy(false),
                },
            );
        } catch (caught) {
            if (!isCancelled(caught)) {
                setError(caught instanceof Error ? caught.message : 'The passkey wasn\u2019t added.');
            }
            setBusy(false);
        }
    }

    return (
        <>
            <section className="mt-12 space-y-1">
                <Heading>Passkeys</Heading>
                <Subheading>Manage your passkeys for passwordless sign-in</Subheading>
            </section>

            <div className="mt-6 space-y-6 text-sm">
                {passkeys.length > 0 && (
                    <ul className="divide-y divide-zinc-200 rounded-xl border border-zinc-200 dark:divide-zinc-700 dark:border-zinc-700">
                        {passkeys.map((passkey) => (
                            <li key={passkey.id} className="flex items-center gap-3 p-4">
                                <KeyRound className="size-5 shrink-0 text-zinc-500" />
                                <div className="min-w-0 flex-1">
                                    <p className="truncate font-medium">{passkey.name}</p>
                                    <p className="text-zinc-500 dark:text-zinc-400">
                                        Added {timeAgo(passkey.created_at)}
                                        {passkey.last_used_at
                                            ? ` \u00b7 Last used ${timeAgo(passkey.last_used_at)}`
                                            : ' \u00b7 Not used yet'}
                                    </p>
                                </div>
                                <AlertDialog>
                                    <AlertDialogTrigger asChild>
                                        <Button variant="outline" size="sm">
                                            Remove
                                        </Button>
                                    </AlertDialogTrigger>
                                    <AlertDialogContent>
                                        <AlertDialogHeader>
                                            <AlertDialogTitle>Remove the passkey {passkey.name}?</AlertDialogTitle>
                                            <AlertDialogDescription>
                                                You won't be able to sign in with it any more. You can still sign in
                                                with your password.
                                            </AlertDialogDescription>
                                        </AlertDialogHeader>
                                        <AlertDialogFooter>
                                            <AlertDialogCancel>Cancel</AlertDialogCancel>
                                            <AlertDialogAction
                                                onClick={() =>
                                                    router.delete(`/settings/passkeys/${passkey.id}`, {
                                                        preserveScroll: true,
                                                    })
                                                }
                                            >
                                                Remove
                                            </AlertDialogAction>
                                        </AlertDialogFooter>
                                    </AlertDialogContent>
                                </AlertDialog>
                            </li>
                        ))}
                    </ul>
                )}

                {!available && <Text>Passkeys need the Console's APP_URL to be its https address.</Text>}

                {available && !supported && <Text>Passkeys are not supported in this browser.</Text>}

                {available && supported && !adding && (
                    <Button type="button" variant="outline" onClick={startAdding}>
                        Add passkey
                    </Button>
                )}

                {available && supported && adding && (
                    <form
                        className="grid max-w-xs gap-4"
                        onSubmit={(event) => {
                            event.preventDefault();
                            void register();
                        }}
                    >
                        <FormField
                            label="Name"
                            name="name"
                            value={name}
                            onChange={(event) => setName(event.target.value)}
                            description="A name that tells you which device this passkey is on."
                            maxLength={100}
                            required
                            error={error ?? undefined}
                        />
                        <div className="flex gap-3">
                            <Button type="submit" disabled={busy || name.trim() === ''}>
                                {busy ? 'Waiting for your passkey\u2026' : 'Register passkey'}
                            </Button>
                            <Button type="button" variant="outline" disabled={busy} onClick={() => setAdding(false)}>
                                Cancel
                            </Button>
                        </div>
                    </form>
                )}
            </div>
        </>
    );
}
