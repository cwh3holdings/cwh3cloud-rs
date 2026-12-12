import { Form } from '@inertiajs/react';

import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { Button } from '@/components/ui/button';
import { Card, CardContent } from '@/components/ui/card';

export default function Create() {
    return (
        <AppLayout
            title="Create a Site"
            description="A Site gets its own Linux user, Postgres database, .env file and HTTPS domain on the Shared Server."
        >
            <Card className="max-w-xl">
                <CardContent>
                    <Form action="/sites" method="post" className="grid gap-6">
                        {({ errors, processing }) => (
                            <>
                                <FormField
                                    label="Name"
                                    name="name"
                                    placeholder="demo"
                                    autoComplete="off"
                                    required
                                    autoFocus
                                    error={errors.name}
                                    hint="Lowercase letters, numbers and underscores. It names the Site's user and database, and can't be changed later."
                                />
                                <FormField
                                    label="GitHub repository"
                                    name="repository"
                                    placeholder="cwh3holdings/cwh3cloud-rust-demo"
                                    autoComplete="off"
                                    required
                                    error={errors.repository}
                                    hint="A public Laravel Rust repository with the CWH3 Cloud build workflow."
                                />
                                <FormField
                                    label="Branch"
                                    name="branch"
                                    defaultValue="main"
                                    autoComplete="off"
                                    required
                                    error={errors.branch}
                                />
                                <FormField
                                    label="Domain"
                                    name="domain"
                                    placeholder="demo.example.com"
                                    autoComplete="off"
                                    required
                                    error={errors.domain}
                                    hint="You'll point its DNS at the Shared Server next."
                                />
                                <Button type="submit" disabled={processing} className="w-fit">
                                    {processing ? 'Creating…' : 'Create Site'}
                                </Button>
                            </>
                        )}
                    </Form>
                </CardContent>
            </Card>
        </AppLayout>
    );
}
