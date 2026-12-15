import { router, useForm } from '@inertiajs/react';
import { Check, Copy, KeyRound } from 'lucide-react';
import { useState } from 'react';

import { Callout } from '@/components/callout';
import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { Heading, SectionHeader, Text, TextLink } from '@/components/typography';
import {
    AlertDialog,
    AlertDialogAction,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
    AlertDialogTrigger,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { timeAgo } from '@/lib/time';

type Token = { id: number; name: string; last_used_at: string | null; created_at: string };

type App = { id: number; name: string; approved_at: string; last_used_at: string | null };

type Props = {
    site: { name: string };
    tokens: Token[];
    apps: App[];
    new_token: string | null;
    mcp_url: string;
};

const TOKEN_PLACEHOLDER = '<token>';

function CopyBlock({ text }: { text: string }) {
    const [copied, setCopied] = useState(false);

    return (
        <div className="flex items-start gap-2 rounded-md bg-zinc-100 p-3 dark:bg-zinc-900">
            <pre className="min-w-0 flex-1 overflow-x-auto font-mono text-xs whitespace-pre-wrap break-all">{text}</pre>
            <Button
                variant="ghost"
                size="sm"
                aria-label="Copy"
                onClick={() => {
                    void navigator.clipboard.writeText(text).then(() => {
                        setCopied(true);
                        window.setTimeout(() => setCopied(false), 2000);
                    });
                }}
            >
                {copied ? <Check /> : <Copy />}
            </Button>
        </div>
    );
}

function Revoke({ site, token }: { site: Props['site']; token: Token }) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button variant="ghost" size="sm" className="ms-auto">
                    Revoke
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>Revoke “{token.name}”?</AlertDialogTitle>
                    <AlertDialogDescription>
                        Agents using it can no longer read this Site. This can&apos;t be undone.
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction
                        onClick={() =>
                            router.delete(`/sites/${site.name}/agents/${token.id}`, { preserveScroll: true })
                        }
                    >
                        Revoke
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

function RevokeApp({ site, app }: { site: Props['site']; app: App }) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button variant="ghost" size="sm" className="ms-auto">
                    Revoke
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>Revoke “{app.name}”?</AlertDialogTitle>
                    <AlertDialogDescription>
                        It can no longer read any Site. To use it again, you&apos;ll need to approve it again.
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction
                        onClick={() =>
                            router.delete(`/sites/${site.name}/agents/apps/${app.id}`, { preserveScroll: true })
                        }
                    >
                        Revoke
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

export default function Agents({ site, tokens, apps, new_token, mcp_url }: Props) {
    const form = useForm({ name: '' });
    const command = `claude mcp add --transport http cwh3-cloud ${mcp_url} --header "Authorization: Bearer ${new_token ?? TOKEN_PLACEHOLDER}"`;

    return (
        <AppLayout
            title="Agent access"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {
                        " · Lets a coding agent working on this Site's repository read its Deployments, logs, requests, failed jobs, migrations, .env names and database schema through the Console's MCP server. Agents can only read, and only this Site."
                    }
                </>
            }
        >
            {new_token && (
                <Callout variant="warning" icon={<KeyRound />} heading="Copy the new token now. It isn't shown again.">
                    <div className="mt-2">
                        <CopyBlock text={new_token} />
                    </div>
                </Callout>
            )}

            <section className="space-y-4">
                <SectionHeader title="Tokens" />
                {tokens.length === 0 ? (
                    <Text>No tokens yet.</Text>
                ) : (
                    <div className="divide-y divide-zinc-200 rounded-xl border border-zinc-200 dark:divide-zinc-700 dark:border-zinc-700">
                        {tokens.map((token) => (
                            <div key={token.id} className="flex flex-wrap items-center gap-3 px-4 py-3">
                                <div>
                                    <Heading>{token.name}</Heading>
                                    <Text>
                                        Made {timeAgo(token.created_at)} ·{' '}
                                        {token.last_used_at ? `last used ${timeAgo(token.last_used_at)}` : 'never used'}
                                    </Text>
                                </div>
                                <Revoke site={site} token={token} />
                            </div>
                        ))}
                    </div>
                )}

                <form
                    className="flex max-w-lg flex-wrap items-end gap-3"
                    onSubmit={(event) => {
                        event.preventDefault();
                        form.post(`/sites/${site.name}/agents`, {
                            preserveScroll: true,
                            onSuccess: () => form.reset(),
                        });
                    }}
                >
                    <div className="min-w-0 flex-1">
                        <FormField
                            label="New token"
                            name="name"
                            description="Name it after who or what uses it, such as your laptop."
                            value={form.data.name}
                            onChange={(event) => form.setData('name', event.target.value)}
                            error={form.errors.name}
                            autoComplete="off"
                            maxLength={100}
                            required
                        />
                    </div>
                    <Button type="submit" disabled={form.processing}>
                        Make token
                    </Button>
                </form>
            </section>

            <section className="space-y-4">
                <SectionHeader title="Apps approved in the browser" />
                <Text>
                    An app such as Claude can connect to <span className="font-mono text-xs">{mcp_url}</span> as a
                    custom connector. You sign in here and approve it, and it gets read-only access to every Site.
                </Text>
                {apps.length === 0 ? (
                    <Text>No apps approved yet.</Text>
                ) : (
                    <div className="divide-y divide-zinc-200 rounded-xl border border-zinc-200 dark:divide-zinc-700 dark:border-zinc-700">
                        {apps.map((app) => (
                            <div key={app.id} className="flex flex-wrap items-center gap-3 px-4 py-3">
                                <div>
                                    <Heading>{app.name}</Heading>
                                    <Text>
                                        Approved {timeAgo(app.approved_at)} ·{' '}
                                        {app.last_used_at ? `last used ${timeAgo(app.last_used_at)}` : 'never used'}
                                    </Text>
                                </div>
                                <RevokeApp site={site} app={app} />
                            </div>
                        ))}
                    </div>
                )}
            </section>

            <section className="space-y-3">
                <SectionHeader title="Connect Claude Code" />
                <Text>
                    Run this in the Site&apos;s repository
                    {new_token ? '' : `, with a token in place of ${TOKEN_PLACEHOLDER}`}:
                </Text>
                <CopyBlock text={command} />
                <Text>
                    Other agents connect to <span className="font-mono text-xs">{mcp_url}</span> over HTTP with the
                    token in an <span className="font-mono text-xs">Authorization: Bearer</span> header.
                </Text>
            </section>
        </AppLayout>
    );
}
