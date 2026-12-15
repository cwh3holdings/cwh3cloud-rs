import { ExternalLink } from 'lucide-react';
import { useState } from 'react';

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

type Props = {
    state: string;
    manifest: string;
    is_configured: boolean;
    connected: Connected | null;
    problem: string | null;
};

/** GitHub's own rule for account and organization names. */
const ORGANIZATION = /^[A-Za-z0-9](?:[A-Za-z0-9]|-(?=[A-Za-z0-9])){0,38}$/;

function createUrl(organization: string, state: string): string {
    const path = organization
        ? `/organizations/${encodeURIComponent(organization)}/settings/apps/new`
        : '/settings/apps/new';

    return `https://github.com${path}?state=${encodeURIComponent(state)}`;
}

export default function GitHub({ state, manifest, is_configured, connected, problem }: Props) {
    const [organization, setOrganization] = useState('');
    const trimmed = organization.trim();
    const organizationError =
        trimmed && !ORGANIZATION.test(trimmed) ? "That isn't a GitHub organization name." : undefined;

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
                    <form method="post" action={createUrl(trimmed, state)}>
                        <input type="hidden" name="manifest" value={manifest} />
                        <Button type="submit" disabled={Boolean(organizationError)}>
                            <ExternalLink />
                            {is_configured ? 'Create a new GitHub App' : 'Create GitHub App'}
                        </Button>
                    </form>
                </div>
            </section>
        </AppLayout>
    );
}
