import { Form, Link, usePage } from '@inertiajs/react';
import { ShieldAlert } from 'lucide-react';

import { Callout } from '@/components/callout';
import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { Heading, Subheading, Text } from '@/components/typography';
import { Button } from '@/components/ui/button';
import { Separator } from '@/components/ui/separator';

interface Props {
    twoFactorEnabled: boolean;
    setupSecret: string | null;
    setupQrCode: string | null;
    recoveryCodesLeft: number;
}

export default function Security({ twoFactorEnabled, setupSecret, setupQrCode, recoveryCodesLeft }: Props) {
    const { recoveryCodes } = usePage().flash;

    return (
        <AppLayout title="Settings" description="Manage your profile and account settings">
            <Separator className="-mt-2" />

            {!twoFactorEnabled && (
                <Callout
                    variant="warning"
                    icon={<ShieldAlert />}
                    heading="Set up two-factor authentication to continue"
                >
                    The Console can only be used once two-factor authentication is turned on for your account.
                </Callout>
            )}

            <div className="flex items-start max-md:flex-col">
                <nav aria-label="Settings" className="me-10 w-full pb-4 md:w-[220px]">
                    <Link
                        href="/settings/security"
                        className="flex h-10 items-center rounded-lg bg-zinc-800/5 px-3 text-sm font-medium text-zinc-800 dark:bg-white/7 dark:text-white"
                    >
                        Security
                    </Link>
                </nav>

                <Separator className="md:hidden" />

                <div className="flex-1 self-stretch max-md:pt-6">
                    <Heading>Two-factor authentication</Heading>
                    <Subheading>Manage your two-factor authentication settings</Subheading>

                    <div className="mt-5 w-full max-w-lg space-y-6 text-sm">
                        {Array.isArray(recoveryCodes) && (
                            <div className="space-y-4 rounded-xl border border-zinc-200 p-4 dark:border-zinc-700">
                                <Heading>2FA recovery codes</Heading>
                                <Text>
                                    Recovery codes let you regain access if you lose your 2FA device. Store them in a
                                    secure password manager. They won't be shown again.
                                </Text>
                                <ul className="grid grid-cols-2 gap-1 rounded-lg bg-zinc-100 p-4 font-mono text-sm dark:bg-white/5">
                                    {recoveryCodes.map((code) => (
                                        <li key={String(code)}>{String(code)}</li>
                                    ))}
                                </ul>
                                <Button asChild>
                                    <Link href="/">Continue</Link>
                                </Button>
                            </div>
                        )}

                        {twoFactorEnabled && (
                            <div className="space-y-4">
                                <Text>
                                    You will be prompted for a secure, random pin during login, which you can retrieve
                                    from the TOTP-supported application on your phone.
                                </Text>
                                <Text>
                                    Each recovery code can be used once to access your account and will be removed after
                                    use. You have {recoveryCodesLeft} left.
                                </Text>
                                <div className="flex flex-wrap gap-3">
                                    <Form action="/settings/recovery-codes" method="post">
                                        <Button type="submit" variant="outline">
                                            Regenerate codes
                                        </Button>
                                    </Form>
                                    <Form action="/settings/two-factor" method="delete">
                                        <Button type="submit" variant="destructive">
                                            Disable 2FA
                                        </Button>
                                    </Form>
                                </div>
                            </div>
                        )}

                        {!twoFactorEnabled && !setupSecret && (
                            <div className="space-y-4">
                                <Text>
                                    When you enable two-factor authentication, you will be prompted for a secure pin
                                    during login. This pin can be retrieved from a TOTP-supported application on your
                                    phone.
                                </Text>
                                <Form action="/settings/two-factor" method="post">
                                    <Button type="submit">Enable 2FA</Button>
                                </Form>
                            </div>
                        )}

                        {!twoFactorEnabled && setupSecret && (
                            <div className="space-y-4">
                                <Text>
                                    To finish enabling two-factor authentication, scan the QR code or enter the setup
                                    key in your authenticator app.
                                </Text>
                                {setupQrCode && (
                                    <div
                                        className="w-48 rounded-lg bg-white p-2"
                                        dangerouslySetInnerHTML={{ __html: setupQrCode }}
                                    />
                                )}
                                <Text>or, enter the code manually</Text>
                                <p className="font-mono text-sm break-all">{setupSecret}</p>
                                <Form action="/settings/two-factor" method="put" className="grid max-w-xs gap-4">
                                    {({ errors, processing }) => (
                                        <>
                                            <FormField
                                                label="Code"
                                                name="code"
                                                inputMode="numeric"
                                                autoComplete="one-time-code"
                                                description="Enter the 6-digit code from your authenticator app."
                                                required
                                                error={errors.code}
                                            />
                                            <Button type="submit" disabled={processing} className="w-fit">
                                                Confirm
                                            </Button>
                                        </>
                                    )}
                                </Form>
                            </div>
                        )}
                    </div>
                </div>
            </div>
        </AppLayout>
    );
}
