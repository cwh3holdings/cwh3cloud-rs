import { Form } from '@inertiajs/react';

import { FormField } from '@/components/form-field';
import { AuthLayout } from '@/components/layouts';
import { PasskeySignIn } from '@/components/passkey-sign-in';
import { Button } from '@/components/ui/button';

export default function ConfirmPassword({ hasPasskey }: { hasPasskey: boolean }) {
    return (
        <AuthLayout
            title="Confirm password"
            description="This is a secure area of the application. Please confirm your password before continuing."
        >
            {hasPasskey && (
                <PasskeySignIn
                    optionsUrl="/passkeys/confirm/options"
                    submitUrl="/passkeys/confirm"
                    label="Confirm with passkey"
                    busyLabel="Confirming…"
                    separator="Or confirm with password"
                />
            )}
            <Form action="/confirm-password" method="post" className="flex flex-col gap-6">
                {({ errors, processing }) => (
                    <>
                        <FormField
                            label="Password"
                            name="password"
                            type="password"
                            autoComplete="current-password"
                            placeholder="Password"
                            autoFocus
                            required
                            error={errors.password}
                        />
                        <Button type="submit" disabled={processing} className="w-full">
                            Confirm
                        </Button>
                    </>
                )}
            </Form>
        </AuthLayout>
    );
}
