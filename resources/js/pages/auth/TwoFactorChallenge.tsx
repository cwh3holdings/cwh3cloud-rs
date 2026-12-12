import { Form } from '@inertiajs/react';
import { useState } from 'react';

import { FormField } from '@/components/form-field';
import { AuthLayout } from '@/components/layouts';
import { Button } from '@/components/ui/button';

export default function TwoFactorChallenge() {
    const [usingRecoveryCode, setUsingRecoveryCode] = useState(false);

    return (
        <AuthLayout
            title={usingRecoveryCode ? 'Recovery code' : 'Authentication code'}
            description={
                usingRecoveryCode
                    ? 'Please confirm access to your account by entering one of your emergency recovery codes.'
                    : 'Enter the authentication code provided by your authenticator application.'
            }
        >
            <Form action="/two-factor-challenge" method="post" className="flex flex-col gap-6">
                {({ errors, processing }) => (
                    <>
                        {usingRecoveryCode ? (
                            <FormField
                                label="Recovery code"
                                name="recovery_code"
                                autoComplete="off"
                                autoFocus
                                required
                                error={errors.recovery_code}
                            />
                        ) : (
                            <FormField
                                label="Code"
                                name="code"
                                inputMode="numeric"
                                autoComplete="one-time-code"
                                autoFocus
                                required
                                error={errors.code}
                            />
                        )}
                        <Button type="submit" disabled={processing} className="w-full">
                            Continue
                        </Button>
                    </>
                )}
            </Form>
            <p className="text-center text-sm text-zinc-600 dark:text-zinc-400">
                <span className="opacity-50">or you can </span>
                <button
                    type="button"
                    onClick={() => setUsingRecoveryCode(!usingRecoveryCode)}
                    className="cursor-pointer font-medium text-zinc-800 underline decoration-zinc-800/20 underline-offset-[6px] hover:decoration-current dark:text-white dark:decoration-white/20"
                >
                    {usingRecoveryCode ? 'login using an authentication code' : 'login using a recovery code'}
                </button>
            </p>
        </AuthLayout>
    );
}
