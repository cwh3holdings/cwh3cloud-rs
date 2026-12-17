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

            <details className="mt-10 max-w-lg">
                <summary className="cursor-pointer text-sm text-muted-foreground">
                    Connect a Site that was created on the server by hand
                </summary>
                <Form action="/sites/connect" method="post" errorBag="connect" className="mt-4 space-y-6">
                    {({ errors, processing }) => (
                        <>
                            <FormField
                                label="Site name on the server"
                                name="name"
                                placeholder="myapp"
                                autoComplete="off"
                                required
                                error={errors.name}
                                description="The Console reads the Site's Domains, port and live Release from the server. A Site that is already running isn't deployed again."
                            />
                            <FormField
                                label="GitHub repo"
                                name="repository"
                                placeholder="example/myapp"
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
                            <Button type="submit" variant="outline" disabled={processing}>
                                Connect
                            </Button>
                        </>
                    )}
                </Form>
            </details>
        </AppLayout>
    );
}
