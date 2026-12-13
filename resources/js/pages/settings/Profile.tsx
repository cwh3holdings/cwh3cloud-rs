import { Form } from '@inertiajs/react';

import { FormField } from '@/components/form-field';
import { SettingsLayout } from '@/components/settings-layout';
import { Button } from '@/components/ui/button';

interface Props {
    user_name: string;
    email: string;
}

export default function Profile({ user_name, email }: Props) {
    return (
        <SettingsLayout heading="Profile" subheading="Update your name and email address">
            <Form action="/settings/profile" method="put" className="my-6 w-full space-y-6">
                {({ errors, processing }) => (
                    <>
                        <FormField
                            label="Name"
                            name="name"
                            type="text"
                            defaultValue={user_name}
                            required
                            autoFocus
                            autoComplete="name"
                            error={errors.name}
                        />
                        <FormField
                            label="Email"
                            name="email"
                            type="email"
                            defaultValue={email}
                            required
                            autoComplete="email"
                            description="You sign in with this address."
                            error={errors.email}
                        />
                        <Button type="submit" disabled={processing}>
                            Save
                        </Button>
                    </>
                )}
            </Form>
        </SettingsLayout>
    );
}
