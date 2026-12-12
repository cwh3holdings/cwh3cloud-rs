import { Form } from '@inertiajs/react';
import { useState } from 'react';

import { FormField } from '@/components/form-field';
import { AuthLayout } from '@/components/layouts';
import { Button } from '@/components/ui/button';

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
            <Form action="/two-factor-challenge" method="post" className="grid gap-4">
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
            <Button
                type="button"
                variant="link"
                onClick={() => setUsingRecoveryCode(!usingRecoveryCode)}
                className="mt-2 w-full"
            >
                {usingRecoveryCode ? 'Use an authenticator code' : 'Use a recovery code'}
            </Button>
        </AuthLayout>
    );
}
