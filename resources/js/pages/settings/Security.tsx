import { Form, Link, usePage } from '@inertiajs/react';

import { AppLayout } from '@/components/layouts';
import { Button, Card, Field } from '@/components/ui';

interface Props {
    twoFactorEnabled: boolean;
    setupSecret: string | null;
    setupQrCode: string | null;
    recoveryCodesLeft: number;
}

export default function Security({ twoFactorEnabled, setupSecret, setupQrCode, recoveryCodesLeft }: Props) {
    const { recoveryCodes } = usePage().flash;

    return (
        <AppLayout title="Security">
            <Card title="Two-factor sign-in">
                {Array.isArray(recoveryCodes) && (
                    <div className="rounded-md border border-amber-300 bg-amber-50 p-4">
                        <p className="font-medium text-amber-900">
                            Save these recovery codes now. They won't be shown again.
                        </p>
                        <ul className="mt-2 grid grid-cols-2 gap-1 font-mono text-sm text-amber-900">
                            {recoveryCodes.map((code) => (
                                <li key={String(code)}>{String(code)}</li>
                            ))}
                        </ul>
                        <Link
                            href="/"
                            className="mt-4 inline-block rounded-md bg-zinc-900 px-4 py-2 text-sm font-medium text-white hover:bg-zinc-700"
                        >
                            I've saved them, continue
                        </Link>
                    </div>
                )}

                {twoFactorEnabled && (
                    <>
                        <p>
                            Two-factor sign-in is on. You have {recoveryCodesLeft} unused recovery{' '}
                            {recoveryCodesLeft === 1 ? 'code' : 'codes'}.
                        </p>
                        <div className="flex gap-3">
                            <Form action="/settings/recovery-codes" method="post">
                                <Button type="submit" variant="secondary">
                                    New recovery codes
                                </Button>
                            </Form>
                            <Form action="/settings/two-factor" method="delete">
                                <Button type="submit" variant="danger">
                                    Turn off
                                </Button>
                            </Form>
                        </div>
                    </>
                )}

                {!twoFactorEnabled && !setupSecret && (
                    <>
                        <p>The Console requires two-factor sign-in. Set it up with an authenticator app to continue.</p>
                        <Form action="/settings/two-factor" method="post">
                            <Button type="submit">Set up two-factor sign-in</Button>
                        </Form>
                    </>
                )}

                {!twoFactorEnabled && setupSecret && (
                    <>
                        <p>
                            Scan this code with your authenticator app, or enter the key by hand. Then enter the code it
                            shows.
                        </p>
                        {setupQrCode && <div className="w-48" dangerouslySetInnerHTML={{ __html: setupQrCode }} />}
                        <p className="font-mono text-sm break-all">{setupSecret}</p>
                        <Form action="/settings/two-factor" method="put" className="max-w-xs space-y-4">
                            {({ errors, processing }) => (
                                <>
                                    <Field
                                        label="Code"
                                        name="code"
                                        inputMode="numeric"
                                        autoComplete="one-time-code"
                                        required
                                        error={errors.code}
                                    />
                                    <Button type="submit" disabled={processing}>
                                        Confirm
                                    </Button>
                                </>
                            )}
                        </Form>
                    </>
                )}
            </Card>
        </AppLayout>
    );
}
