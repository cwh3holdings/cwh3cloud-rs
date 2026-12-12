import { Form } from '@inertiajs/react';

import { FormField } from '@/components/form-field';
import { AuthLayout } from '@/components/layouts';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Label } from '@/components/ui/label';

export default function Login() {
    return (
        <AuthLayout title="Log in to your account" description="Enter your email and password below to log in">
            <Form action="/login" method="post" className="flex flex-col gap-6">
                {({ errors, processing }) => (
                    <>
                        <FormField
                            label="Email address"
                            name="email"
                            type="email"
                            autoComplete="email"
                            placeholder="email@example.com"
                            autoFocus
                            required
                            error={errors.email}
                        />
                        <FormField
                            label="Password"
                            name="password"
                            type="password"
                            autoComplete="current-password"
                            placeholder="Password"
                            required
                            error={errors.password}
                        />
                        <div className="flex items-center gap-2">
                            <Checkbox id="remember" name="remember" value="true" defaultChecked />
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
