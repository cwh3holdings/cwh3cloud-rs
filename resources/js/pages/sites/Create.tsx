import { Form } from '@inertiajs/react';

import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { Button } from '@/components/ui/button';
import { Label } from '@/components/ui/label';

const KINDS = [
    {
        value: 'rust',
        name: 'Laravel Rust',
        description: 'A Laravel Rust app. It is deployed as soon as the Site is set up.',
    },
    {
        value: 'php',
        name: 'Laravel PHP',
        description:
            "A Laravel app on PHP 8.5. It shows a placeholder page for now: the Console can't deploy PHP Sites yet.",
    },
];

/** What the Site runs. Nothing is picked beforehand, since it can't be changed later. */
function KindField({ error }: { error?: string }) {
    return (
        <fieldset className="grid gap-2">
            <Label asChild className="leading-tight">
                <legend>What it runs</legend>
            </Label>
            <p className="text-sm text-zinc-500 dark:text-white/60">Can't be changed later.</p>
            <div className="grid gap-3 sm:grid-cols-2">
                {KINDS.map((kind) => (
                    <label
                        key={kind.value}
                        className="flex cursor-pointer items-start gap-3 rounded-lg border p-3 has-checked:border-primary has-focus-visible:ring-2 has-focus-visible:ring-ring"
                    >
                        <input
                            type="radio"
                            name="kind"
                            value={kind.value}
                            required
                            className="mt-0.5 size-4 shrink-0 accent-primary outline-none"
                        />
                        <span className="grid gap-1">
                            <span className="text-sm font-medium">{kind.name}</span>
                            <span className="text-sm text-zinc-500 dark:text-white/60">{kind.description}</span>
                        </span>
                    </label>
                ))}
            </div>
            {error && <p className="text-sm font-medium text-red-500 dark:text-red-400">{error}</p>}
        </fieldset>
    );
}

export default function Create() {
    return (
        <AppLayout
            title="Create a Site"
            description="Sets it up on the Shared Server (Linux user, database, HTTPS, .env). Its Domain gets an A record in Route 53 when the Console has an AWS key; otherwise point its DNS at the server yourself."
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
                        <KindField error={errors.kind} />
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
