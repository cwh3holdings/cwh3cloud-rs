import { Form } from '@inertiajs/react';

import { FormField } from '@/components/form-field';
import { AuthLayout } from '@/components/layouts';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Label } from '@/components/ui/label';

export default function Login() {
    return (
        <AuthLayout title="Log in" description="Sign in to manage your Sites.">
            <Form action="/login" method="post" className="grid gap-4">
                {({ errors, processing }) => (
                    <>
                        <FormField
                            label="Email"
                            name="email"
                            type="email"
                            autoComplete="username"
                            autoFocus
                            required
                            error={errors.email}
                        />
                        <FormField
                            label="Password"
                            name="password"
                            type="password"
                            autoComplete="current-password"
                            required
                            error={errors.password}
                        />
                        <div className="flex items-center gap-2">
                            <Checkbox id="remember" name="remember" value="true" />
                            <Label htmlFor="remember">Remember me</Label>
                        </div>
                        <Button type="submit" disabled={processing} className="w-full">
                            Log in
                        </Button>
                    </>
                )}
            </Form>
        </AuthLayout>
    );
}
