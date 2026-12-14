import { Form } from '@inertiajs/react';

import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { Button } from '@/components/ui/button';

export default function Create() {
    return (
        <AppLayout
            title="Create a Site"
            description="Sets it up on the Shared Server (Linux user, database, HTTPS, .env). Its Domain gets an A record in Route 53 when the Console has an AWS key; otherwise point its DNS at the server yourself. Then deploy the branch."
        >
            <Form action="/sites" method="post" className="max-w-lg space-y-6">
                {({ errors, processing }) => (
                    <>
                        <FormField
                            label="Site name"
                            name="name"
                            placeholder="myapp"
                            autoComplete="off"
                            required
                            autoFocus
                            error={errors.name}
                            description="Used for its Linux user and database. Can't be changed later."
                        />
                        <FormField
                            label="Domain"
                            name="domain"
                            placeholder="api.example.com"
                            autoComplete="off"
                            required
                            error={errors.domain}
                        />
                        <FormField
                            label="GitHub repo"
                            name="repository"
                            placeholder="cwh3holdings/myapp-api"
                            autoComplete="off"
                            required
                            error={errors.repository}
                        />
                        <FormField
                            label="Branch"
                            name="branch"
                            defaultValue="main"
                            autoComplete="off"
                            required
                            error={errors.branch}
                        />
                        <Button type="submit" disabled={processing}>
                            Create Site
                        </Button>
                    </>
                )}
            </Form>
        </AppLayout>
    );
}
