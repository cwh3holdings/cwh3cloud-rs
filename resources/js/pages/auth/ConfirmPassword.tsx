import { Form } from '@inertiajs/react';

import { AuthLayout } from '@/components/layouts';
import { Button, Field } from '@/components/ui';

export default function ConfirmPassword() {
    return (
        <AuthLayout title="Confirm your password" description="This page holds secrets, so enter your password again.">
            <Form action="/confirm-password" method="post" className="space-y-4">
                {({ errors, processing }) => (
                    <>
                        <Field
                            label="Password"
                            name="password"
                            type="password"
                            autoComplete="current-password"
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
