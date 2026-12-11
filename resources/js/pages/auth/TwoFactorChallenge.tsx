import { Form } from '@inertiajs/react';
import { useState } from 'react';

import { AuthLayout } from '@/components/layouts';
import { Button, Field } from '@/components/ui';

export default function TwoFactorChallenge() {
    const [usingRecoveryCode, setUsingRecoveryCode] = useState(false);

    return (
        <AuthLayout
            title="Two-factor sign-in"
            description={
                usingRecoveryCode
                    ? 'Enter one of your recovery codes. Each one works once.'
                    : 'Enter the 6-digit code from your authenticator app.'
            }
        >
            <Form action="/two-factor-challenge" method="post" className="space-y-4">
                {({ errors, processing }) => (
                    <>
                        {usingRecoveryCode ? (
                            <Field
                                label="Recovery code"
                                name="recovery_code"
                                autoComplete="off"
                                autoFocus
                                required
                                error={errors.recovery_code}
                            />
                        ) : (
                            <Field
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
            <button
                type="button"
                onClick={() => setUsingRecoveryCode(!usingRecoveryCode)}
                className="mt-4 text-sm text-zinc-600 underline hover:text-zinc-900"
            >
                {usingRecoveryCode ? 'Use an authenticator code' : 'Use a recovery code'}
            </button>
        </AuthLayout>
    );
}
