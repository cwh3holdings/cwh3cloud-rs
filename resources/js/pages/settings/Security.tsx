import { Form, Link, usePage } from '@inertiajs/react';

import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';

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
            <Card>
                <CardHeader>
                    <CardTitle>Two-factor sign-in</CardTitle>
                    <CardDescription>
                        A code from your authenticator app is needed every time you sign in.
                    </CardDescription>
                    <CardAction>
                        {twoFactorEnabled ? <Badge>On</Badge> : <Badge variant="outline">Off</Badge>}
                    </CardAction>
                </CardHeader>
                <CardContent className="grid gap-4">
                    {Array.isArray(recoveryCodes) && (
                        <>
                            <Alert>
                                <AlertTitle>Save these recovery codes now. They won't be shown again.</AlertTitle>
                                <AlertDescription>
                                    <ul className="grid grid-cols-2 gap-1 font-mono text-foreground">
                                        {recoveryCodes.map((code) => (
                                            <li key={String(code)}>{String(code)}</li>
                                        ))}
                                    </ul>
                                </AlertDescription>
                            </Alert>
                            <Button asChild className="w-fit">
                                <Link href="/">I've saved them, continue</Link>
                            </Button>
                        </>
                    )}

                    {twoFactorEnabled && (
                        <>
                            <p className="text-muted-foreground">
                                You have {recoveryCodesLeft} unused recovery{' '}
                                {recoveryCodesLeft === 1 ? 'code' : 'codes'}.
                            </p>
                            <div className="flex gap-3">
                                <Form action="/settings/recovery-codes" method="post">
                                    <Button type="submit" variant="outline">
                                        New recovery codes
                                    </Button>
                                </Form>
                                <Form action="/settings/two-factor" method="delete">
                                    <Button type="submit" variant="destructive">
                                        Turn off
                                    </Button>
                                </Form>
                            </div>
                        </>
                    )}

                    {!twoFactorEnabled && !setupSecret && (
                        <>
                            <p className="text-muted-foreground">
                                The Console requires two-factor sign-in. Set it up with an authenticator app to
                                continue.
                            </p>
                            <Form action="/settings/two-factor" method="post">
                                <Button type="submit">Set up two-factor sign-in</Button>
                            </Form>
                        </>
                    )}

                    {!twoFactorEnabled && setupSecret && (
                        <>
                            <p className="text-muted-foreground">
                                Scan this code with your authenticator app, or enter the key by hand. Then enter the
                                code it shows.
                            </p>
                            {setupQrCode && (
                                <div
                                    className="w-48 rounded-md bg-white p-2"
                                    dangerouslySetInnerHTML={{ __html: setupQrCode }}
                                />
                            )}
                            <p className="font-mono text-sm break-all">{setupSecret}</p>
                            <Form action="/settings/two-factor" method="put" className="grid max-w-xs gap-4">
                                {({ errors, processing }) => (
                                    <>
                                        <FormField
                                            label="Code"
                                            name="code"
                                            inputMode="numeric"
                                            autoComplete="one-time-code"
                                            required
                                            error={errors.code}
                                        />
                                        <Button type="submit" disabled={processing} className="w-fit">
                                            Confirm
                                        </Button>
                                    </>
                                )}
                            </Form>
                        </>
                    )}
                </CardContent>
            </Card>
        </AppLayout>
    );
}
