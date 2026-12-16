import { ExternalLink } from 'lucide-react';
import { useEffect, useState } from 'react';

import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { Heading, panel, SectionHeader, Text, TextLink } from '@/components/typography';
import { Alert, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

type Connected = {
    name: string;
    owner: string | null;
    install_url: string;
};

type Installation = {
    account: string;
    manage_url: string;
    repositories: { name: string; sites: string[] }[];
};

type Props = {
    state: string;
    manifest: string;
    is_configured: boolean;
    connected: Connected | null;
    problem: string | null;
    /** Where the App is installed and what it can read there; null when GitHub couldn't be asked. */
    installations: Installation[] | null;
    /** Sites whose repository the App can't read, so they can't be deployed. */
    unreachable: string[];
};

/** GitHub's own rule for account and organization names. */
const ORGANIZATION = /^[A-Za-z0-9](?:[A-Za-z0-9]|-(?=[A-Za-z0-9])){0,38}$/;

/** What GitHub said about a name, as the Console passes it on. */
type Kind = 'organization' | 'user' | 'missing' | 'unchecked';

/** How long to wait after the last keystroke before asking GitHub, so typing doesn't ask once a letter. */
const CHECK_DELAY_MS = 400;

function createUrl(organization: string, state: string): string {
    const path = organization
        ? `/organizations/${encodeURIComponent(organization)}/settings/apps/new`
        : '/settings/apps/new';

    return `https://github.com${path}?state=${encodeURIComponent(state)}`;
}

export default function GitHub({
    state,
    manifest,
    is_configured,
    connected,
    problem,
    installations,
    unreachable,
}: Props) {
    const [organization, setOrganization] = useState('');
    const [checked, setChecked] = useState<{ name: string; kind: Kind } | null>(null);
    const trimmed = organization.trim();
    const isWellFormed = !trimmed || ORGANIZATION.test(trimmed);

    useEffect(() => {
        if (!trimmed || !isWellFormed) {
            return;
        }
        const controller = new AbortController();
        const timer = window.setTimeout(() => {
            fetch(`/server/github/accounts/${encodeURIComponent(trimmed)}`, {
                headers: { accept: 'application/json' },
                signal: controller.signal,
            })
                .then((response) => (response.ok ? response.json() : { kind: 'unchecked' }))
                .then((answer: { kind: Kind }) => setChecked({ name: trimmed, kind: answer.kind }))
                .catch((error: unknown) => {
                    if (!controller.signal.aborted) {
                        setChecked({ name: trimmed, kind: 'unchecked' });
                    }
                    return error;
                });
        }, CHECK_DELAY_MS);

        return () => {
            controller.abort();
            window.clearTimeout(timer);
        };
    }, [trimmed, isWellFormed]);

    const kind = checked?.name === trimmed ? checked.kind : null;
    const organizationError = !isWellFormed
        ? "That isn't a GitHub organization name."
        : kind === 'missing'
          ? 'GitHub has no organization by that name. Check the spelling.'
          : kind === 'user'
            ? `${trimmed} is a person’s account, not an organization. To create the App there, sign in to GitHub as ${trimmed} and leave this box empty.`
            : undefined;
    const organizationNote = !trimmed
        ? undefined
        : kind === 'organization'
          ? `${trimmed} is a GitHub organization.`
          : kind === 'unchecked'
            ? 'GitHub couldn’t be asked about that name just now, so check the spelling yourself before you go on.'
            : isWellFormed && kind === null
              ? 'Checking with GitHub…'
              : undefined;
    const canCreate = !trimmed || kind === 'organization' || kind === 'unchecked';

    return (
        <AppLayout
            title="GitHub App"
            description={
                <>
                    <TextLink href="/">Shared Server</TextLink>
                    {
                        ' · The Console reads each Site’s repository and its Builds through a GitHub App of its own, and GitHub tells it about every push.'
                    }
                </>
            }
        >
            {problem && (
                <Alert variant="destructive">
                    <AlertTitle>{problem}</AlertTitle>
                </Alert>
            )}

            {connected && (
                <div className={cn(panel, 'space-y-2')}>
                    <Heading>{connected.name}</Heading>
                    <Text>
                        {connected.owner ? `Owned by ${connected.owner}. ` : ''}
                        Each Site’s repository has to be one the App can read.{' '}
                        <TextLink href={connected.install_url}>Choose its repositories on GitHub</TextLink>
                    </Text>
                </div>
            )}

            {connected && unreachable.length > 0 && (
                <Alert variant="destructive">
                    <AlertTitle>
                        {unreachable.length === 1
                            ? `The App can’t read ${unreachable[0]}’s repository, so that Site can’t be deployed.`
                            : `The App can’t read the repositories of ${unreachable.join(', ')}, so those Sites can’t be deployed.`}{' '}
                        <TextLink href={connected.install_url}>Add them on GitHub</TextLink>
                    </AlertTitle>
                </Alert>
            )}

            {connected && (
                <section className="space-y-4">
                    <SectionHeader title="Repositories the App can read" />
                    {installations === null ? (
                        <Text>GitHub didn’t list the App’s repositories just now. Reload the page to try again.</Text>
                    ) : installations.length === 0 ? (
                        <Text>
                            The App isn’t installed anywhere yet.{' '}
                            <TextLink href={connected.install_url}>Install it on GitHub</TextLink>
                        </Text>
                    ) : (
                        installations.map((installation) => (
                            <div key={installation.manage_url} className={cn(panel, 'space-y-3')}>
                                <div className="flex flex-wrap items-baseline justify-between gap-2">
                                    <Heading>{installation.account}</Heading>
                                    <TextLink href={installation.manage_url}>Change on GitHub</TextLink>
                                </div>
                                {installation.repositories.length === 0 ? (
                                    <Text>No repositories are chosen for the App here yet.</Text>
                                ) : (
                                    <ul className="divide-y divide-zinc-200 text-sm dark:divide-white/10">
                                        {installation.repositories.map((repository) => (
                                            <li
                                                key={repository.name}
                                                className="flex flex-wrap items-baseline justify-between gap-2 py-2"
                                            >
                                                <span className="font-mono">{repository.name}</span>
                                                <span className="text-zinc-500 dark:text-white/60">
                                                    {repository.sites.length > 0
                                                        ? `Used by ${repository.sites.join(', ')}`
                                                        : 'No Site uses it'}
                                                </span>
                                            </li>
                                        ))}
                                    </ul>
                                )}
                            </div>
                        ))
                    )}
                </section>
            )}

            <section className="space-y-4">
                <SectionHeader title={is_configured ? 'Replace the GitHub App' : 'Create the GitHub App'} />
                <div className="max-w-2xl space-y-3">
                    <Text>
                        GitHub opens with the App already filled in: it can only read code, gets push events, and isn’t
                        public. Change its name there if GitHub says it’s taken, then press Create. GitHub sends you
                        back here, the Console saves the App’s key and settings and restarts, and GitHub asks which
                        repositories the App can read.
                    </Text>
                    {is_configured && (
                        <Text>
                            The Console stops using its current App once the new one is saved. Delete the old App on
                            GitHub afterwards.
                        </Text>
                    )}
                    <FormField
                        label="GitHub organization (optional)"
                        description="A private App can only be installed where it’s created. If your repositories belong to an organization, enter it here; leave it empty for your own account."
                        name="organization"
                        value={organization}
                        onChange={(event) => setOrganization(event.target.value)}
                        error={organizationError}
                        autoComplete="off"
                    />
                    {organizationNote && (
                        <p className="text-sm text-zinc-500 dark:text-white/60" aria-live="polite">
                            {organizationNote}
                        </p>
                    )}
                    <form method="post" action={createUrl(trimmed, state)}>
                        <input type="hidden" name="manifest" value={manifest} />
                        <Button type="submit" disabled={!canCreate}>
                            <ExternalLink />
                            {is_configured ? 'Create a new GitHub App' : 'Create GitHub App'}
                        </Button>
                    </form>
                </div>
            </section>
        </AppLayout>
    );
}
