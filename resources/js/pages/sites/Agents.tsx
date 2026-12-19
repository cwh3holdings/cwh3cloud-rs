import { router, useForm } from '@inertiajs/react';
import { KeyRound } from 'lucide-react';

import { Callout } from '@/components/callout';
import { CopyBlock } from '@/components/copy-block';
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
    site: { name: string; repository: string };
    tokens: Token[];
    apps: App[];
    new_token: string | null;
    mcp_url: string;
    token_variable: string;
    mcp_json: string;
};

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

function ConnectSteps({
    site,
    token,
    tokenVariable,
    mcpJson,
}: {
    site: Props['site'];
    token: string;
    tokenVariable: string;
    mcpJson: string;
}) {
    return (
        <div className="space-y-4">
            <div className="space-y-2">
                <Heading>1. In the Site&apos;s repo: add .mcp.json</Heading>
                <Text>
                    Save this as <span className="font-mono text-xs">.mcp.json</span> in the root of{' '}
                    <span className="font-mono text-xs">{site.repository}</span> and commit it. It has no secret in it:
                    it reads the token from <span className="font-mono text-xs">{tokenVariable}</span>.
                </Text>
                <CopyBlock text={mcpJson} />
            </div>
            <div className="space-y-2">
                <Heading>2. On your computer: give Claude Code the token</Heading>
                <Text>
                    Run this in your WSL terminal (the prompt ends in $), then open a new terminal and start Claude Code
                    in the Site&apos;s repo from it:
                </Text>
                <CopyBlock text={`echo 'export ${tokenVariable}=${token}' >> ~/.bashrc`} />
            </div>
            <div className="space-y-2">
                <Heading>3. For Claude Code on the web (optional)</Heading>
                <Text>
                    Add an environment variable called <span className="font-mono text-xs">{tokenVariable}</span>, with
                    the token as its value, in the settings of the cloud environment the Site&apos;s sessions use. New
                    sessions pick it up.
                </Text>
            </div>
            <Text>
                To check it works, type <span className="font-mono text-xs">/mcp</span> in Claude Code: cwh3-cloud
                should show as connected.
            </Text>
        </div>
    );
}

export default function Agents({ site, tokens, apps, new_token, mcp_url, token_variable, mcp_json }: Props) {
    const form = useForm({ name: '' });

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
                    <div className="mt-2 space-y-4">
                        <Text>
                            The Console keeps only a fingerprint of it. Anyone with it can read this Site&apos;s logs,
                            so keep it out of the repo.
                        </Text>
                        <CopyBlock text={new_token} />
                        <ConnectSteps site={site} token={new_token} tokenVariable={token_variable} mcpJson={mcp_json} />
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
                    Make a token above for each computer or cloud environment, so one can be revoked without stopping
                    the others. The new token is shown once, with these steps filled in.
                </Text>
                <Text>
                    The Site&apos;s repo needs this <span className="font-mono text-xs">.mcp.json</span> in its root. It
                    reads the token from <span className="font-mono text-xs">{token_variable}</span>:
                </Text>
                <CopyBlock text={mcp_json} />
                <Text>
                    Other agents connect to <span className="font-mono text-xs">{mcp_url}</span> over HTTP with the
                    token in an <span className="font-mono text-xs">Authorization: Bearer</span> header.
                </Text>
            </section>
        </AppLayout>
    );
}
