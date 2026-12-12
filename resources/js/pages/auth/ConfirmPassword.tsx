import { Form } from '@inertiajs/react';

import { FormField } from '@/components/form-field';
import { AuthLayout } from '@/components/layouts';
import { Button } from '@/components/ui/button';

export default function ConfirmPassword() {
    return (
        <AuthLayout title="Confirm your password" description="This page holds secrets, so enter your password again.">
            <Form action="/confirm-password" method="post" className="grid gap-4">
                {({ errors, processing }) => (
                    <>
                        <FormField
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
