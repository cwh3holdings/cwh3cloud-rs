import { Form, Link, usePage } from '@inertiajs/react';
import { ShieldAlert } from 'lucide-react';

import { Callout } from '@/components/callout';
import { FormField } from '@/components/form-field';
import { PasskeysSection, type PasskeyRow } from '@/components/passkeys-section';
import { SettingsLayout } from '@/components/settings-layout';
import { Heading, Subheading, Text } from '@/components/typography';
import { Button } from '@/components/ui/button';

interface Props {
    twoFactorEnabled: boolean;
    setupSecret: string | null;
    setupQrCode: string | null;
    recoveryCodesLeft: number;
    passkeys: PasskeyRow[];
    passkeysAvailable: boolean;
}

export default function Security({
    twoFactorEnabled,
    setupSecret,
    setupQrCode,
    recoveryCodesLeft,
    passkeys,
    passkeysAvailable,
}: Props) {
    const { recoveryCodes } = usePage().flash;

    return (
        <SettingsLayout
            heading="Update password"
            subheading="Ensure your account is using a long, random password to stay secure"
            notice={
                !twoFactorEnabled && (
                    <Callout
                        variant="warning"
                        icon={<ShieldAlert />}
                        heading="Set up two-factor authentication to continue"
                    >
                        The Console can only be used once two-factor authentication is turned on for your account.
                    </Callout>
                )
            }
        >
            <Form action="/settings/password" method="put" resetOnError resetOnSuccess className="mt-6 space-y-6">
                {({ errors, processing }) => (
                    <>
                        <FormField
                            label="Current password"
                            name="current_password"
                            type="password"
                            required
                            autoComplete="current-password"
                            error={errors.current_password}
                        />
                        <FormField
                            label="New password"
                            name="password"
                            type="password"
                            required
                            autoComplete="new-password"
                            error={errors.password}
                        />
                        <FormField
                            label="Confirm password"
                            name="password_confirmation"
                            type="password"
                            required
                            autoComplete="new-password"
                            error={errors.password_confirmation}
                        />
                        <Button type="submit" disabled={processing}>
                            Save
                        </Button>
                    </>
                )}
            </Form>

            <section className="mt-12 space-y-1">
                <Heading>Two-factor authentication</Heading>
                <Subheading>Manage your two-factor authentication settings</Subheading>
            </section>

            <div className="mt-6 space-y-6 text-sm">
                {Array.isArray(recoveryCodes) && (
                    <div className="space-y-4 rounded-xl border border-zinc-200 p-4 dark:border-zinc-700">
                        <Heading>2FA recovery codes</Heading>
                        <Text>
                            Recovery codes let you regain access if you lose your 2FA device. Store them in a secure
                            password manager. They won't be shown again.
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
                            You will be prompted for a secure, random pin during login, which you can retrieve from the
                            TOTP-supported application on your phone.
                        </Text>
                        <Text>
                            Each recovery code can be used once to access your account and will be removed after use.
                            You have {recoveryCodesLeft} left.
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
                            When you enable two-factor authentication, you will be prompted for a secure pin during
                            login. This pin can be retrieved from a TOTP-supported application on your phone.
                        </Text>
                        <Form action="/settings/two-factor" method="post">
                            <Button type="submit">Enable 2FA</Button>
                        </Form>
                    </div>
                )}

                {!twoFactorEnabled && setupSecret && (
                    <div className="space-y-4">
                        <Text>
                            To finish enabling two-factor authentication, scan the QR code or enter the setup key in
                            your authenticator app.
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

            <PasskeysSection passkeys={passkeys} available={passkeysAvailable} />
        </SettingsLayout>
    );
}
