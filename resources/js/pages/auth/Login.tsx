import { Form } from '@inertiajs/react';

import { AuthLayout } from '@/components/layouts';
import { Button, Field } from '@/components/ui';

export default function Login() {
    return (
        <AuthLayout title="Log in" description="Sign in to manage your Sites.">
            <Form action="/login" method="post" className="space-y-4">
                {({ errors, processing }) => (
                    <>
                        <Field
                            label="Email"
                            name="email"
                            type="email"
                            autoComplete="username"
                            autoFocus
                            required
                            error={errors.email}
                        />
                        <Field
                            label="Password"
                            name="password"
                            type="password"
                            autoComplete="current-password"
                            required
                            error={errors.password}
                        />
                        <label className="flex items-center gap-2 text-sm text-zinc-700">
                            <input type="checkbox" name="remember" value="true" /> Remember me
                        </label>
                        <Button type="submit" disabled={processing} className="w-full">
                            Log in
                        </Button>
                    </>
                )}
            </Form>
        </AuthLayout>
    );
}
