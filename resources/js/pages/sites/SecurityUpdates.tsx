import { router } from '@inertiajs/react';
import { LoaderCircle, RefreshCw } from 'lucide-react';
import { useEffect, useState } from 'react';

import { Callout } from '@/components/callout';
import { CopyBlock } from '@/components/copy-block';
import { AppLayout } from '@/components/layouts';
import { panel, SectionHeader, Text, TextLink } from '@/components/typography';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { timeAgo } from '@/lib/time';
import { cn } from '@/lib/utils';

/** GitHub takes a minute or so for each step. */
const CHECK_AGAIN_MS = 30_000;

type Severity = 'critical' | 'high' | 'unrated' | 'medium' | 'low';

type UnsafePackage = {
    name: string;
    version: string;
    fixed_in: string | null;
    advisories: { title: string; url: string | null; severity: Severity }[];
};

/** The next step to a Site without the holes (src/support/package_check.rs). */
type Fix =
    | { step: 'add_workflow'; url: string; path: string; content: string }
    | { step: 'wait'; url: string }
    | { step: 'merge'; url: string; left: string[] }
    | { step: 'deploy'; url: string }
    | { step: 'upstream' };

type Props = {
    site: { name: string; kind: 'rust' | 'php'; repository: string; branch: string; auto_deploy: boolean };
    /** False while the Site isn't live here, or the Console can't read GitHub. */
    is_watched: boolean;
    /** Null until the first check. Times are in seconds. */
    check: { checked_at: number | null; error: string | null; packages: UnsafePackage[]; fix: Fix | null } | null;
    /** What to give a coding agent. */
    instructions: string | null;
};

const SEVERITIES: Record<Severity, ['red' | 'amber' | 'zinc', string]> = {
    critical: ['red', 'Critical'],
    high: ['red', 'High'],
    unrated: ['red', 'Not rated'],
    medium: ['amber', 'Medium'],
    low: ['zinc', 'Low'],
};

const isSerious = (entry: UnsafePackage) =>
    entry.advisories.some(({ severity }) => severity === 'critical' || severity === 'high' || severity === 'unrated');

function GitHubButton({
    href,
    variant,
    children,
}: {
    href: string;
    variant?: 'default' | 'outline';
    children: React.ReactNode;
}) {
    return (
        <Button asChild size="sm" variant={variant}>
            <a href={href} target="_blank" rel="noreferrer">
                {children}
            </a>
        </Button>
    );
}

function Waiting({ children }: { children: React.ReactNode }) {
    return (
        <Text className="flex items-center gap-2">
            <LoaderCircle className="size-4 shrink-0 animate-spin" />
            {children}
        </Text>
    );
}

/** The one thing to do now, in words that need no knowledge of GitHub. */
function NextStep({ site, fix }: { site: Props['site']; fix: Fix }) {
    if (fix.step === 'add_workflow') {
        return (
            <>
                <Text>
                    Have GitHub prepare the updates for you. This needs one small file in the app's repository, only
                    once.
                </Text>
                <ol className="list-decimal space-y-1 ps-5 text-sm text-zinc-500 dark:text-white/70">
                    <li>Press the button. GitHub opens with the file filled in.</li>
                    <li>
                        Press <strong>Commit changes</strong> there, and once more in the box that opens.
                    </li>
                    <li>Come back here. In a few minutes this page shows the update, ready to use.</li>
                </ol>
                <GitHubButton href={fix.url}>Add the file on GitHub</GitHubButton>
                <details className="text-sm">
                    <summary className="cursor-pointer text-muted-foreground">Or add {fix.path} yourself</summary>
                    <CopyBlock text={fix.content} />
                </details>
            </>
        );
    }
    if (fix.step === 'wait') {
        return (
            <>
                <Text>
                    GitHub looks for updates once a day, and a few minutes after you add the file. This page shows the
                    update as soon as it's ready.
                </Text>
                <Text>
                    If GitHub has already looked and nothing shows here, the app itself has to change before it can use
                    the fixed versions. Give the text under "Or have it fixed" to your coding agent.
                </Text>
                <GitHubButton href={fix.url} variant="outline">
                    See it on GitHub
                </GitHubButton>
            </>
        );
    }
    if (fix.step === 'merge') {
        return (
            <>
                <Text>GitHub has prepared the update. To put it in the app:</Text>
                <ol className="list-decimal space-y-1 ps-5 text-sm text-zinc-500 dark:text-white/70">
                    <li>
                        Press the button, then <strong>Create pull request</strong> on GitHub, twice.
                    </li>
                    <li>
                        Wait until its checks are green, if the app has any. Then press the green merge button and
                        confirm.
                    </li>
                    <li>
                        {site.auto_deploy
                            ? 'Come back here. GitHub builds the app again and it goes live by itself.'
                            : "Come back here. Once GitHub has built the app again, press Deploy on the Site's page."}
                    </li>
                </ol>
                {fix.left.length > 0 && (
                    <Text>
                        It doesn't fix everything: {fix.left.join(', ')} would still have a hole, because the app has to
                        change first or there is no fixed version yet.
                    </Text>
                )}
                <GitHubButton href={fix.url}>Merge the update</GitHubButton>
            </>
        );
    }
    if (fix.step === 'deploy') {
        return (
            <>
                {site.auto_deploy ? (
                    <Waiting>
                        The update is in the app's repository. GitHub builds it, and then it goes live by itself.
                    </Waiting>
                ) : (
                    <Text>
                        The update is in the app's repository but isn't live yet. Once GitHub has built it, press Deploy
                        on <TextLink href={`/sites/${site.name}`}>the Site's page</TextLink>.
                    </Text>
                )}
                <Text>If it takes longer than 15 minutes, see on GitHub whether the build failed.</Text>
                <GitHubButton href={fix.url} variant="outline">
                    See it on GitHub
                </GitHubButton>
            </>
        );
    }

    return (
        <Text>
            The fix comes with a new version of {site.repository}, whose owner has to make it. There is nothing to do
            here until then.
        </Text>
    );
}

export default function SecurityUpdates({ site, is_watched, check, instructions }: Props) {
    const [checking, setChecking] = useState(false);
    const checkNow = () =>
        router.post(
            `/sites/${site.name}/security-updates/check`,
            {},
            {
                preserveScroll: true,
                preserveState: true,
                onStart: () => setChecking(true),
                onFinish: () => setChecking(false),
            },
        );

    // Follows the owner's steps on GitHub, so the page is right when they come back to it.
    const packages = check?.packages ?? [];
    const isFixing = is_watched && packages.length > 0;
    useEffect(() => {
        if (!isFixing) {
            return;
        }
        const timer = window.setInterval(checkNow, CHECK_AGAIN_MS);

        return () => window.clearInterval(timer);
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [isFixing, site.name]);

    const serious = packages.filter(isSerious).length;
    const checkedAt = check?.checked_at ? new Date(check.checked_at * 1000).toISOString() : null;

    return (
        <AppLayout
            title="Security updates"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {' · Packages the app uses that have known security holes. Checked every 6 hours.'}
                </>
            }
        >
            {!is_watched ? (
                <Callout variant="zinc" heading="This Site's packages aren't checked now">
                    They are checked while the Site is live on this server and the Console's GitHub App is set up.
                </Callout>
            ) : check?.error ? (
                <Callout variant="warning" heading="The last check didn't work">
                    {check.error} The Console tries again every hour.
                </Callout>
            ) : null}

            {is_watched && check === null && (
                <Callout variant="zinc" heading="Not checked yet">
                    The first check runs within a few minutes.
                </Callout>
            )}
            {packages.length > 0 && (
                <Callout
                    variant={serious > 0 ? 'destructive' : 'warning'}
                    heading={
                        serious > 0
                            ? `${serious === 1 ? '1 package has' : `${serious} packages have`} a serious security hole`
                            : 'Only less serious holes'
                    }
                >
                    {serious > 0
                        ? "GitHub won't build the app again until this is fixed, so new versions of it can't go live either."
                        : 'These send no alert. Fix them when it suits you.'}
                    {site.kind === 'rust' &&
                        serious === 0 &&
                        ' GitHub may still refuse to build the app because of them.'}
                </Callout>
            )}
            {checkedAt && packages.length === 0 && <Callout variant="success" heading="No known security holes" />}

            {is_watched && (
                <div className="flex flex-wrap items-center gap-3">
                    <Button variant="outline" size="sm" disabled={checking} onClick={checkNow}>
                        <RefreshCw className={cn(checking && 'animate-spin')} />
                        Check again
                    </Button>
                    {checkedAt && <Text>Last checked {timeAgo(checkedAt)}.</Text>}
                </div>
            )}

            {packages.length > 0 && check?.fix && (
                <section className={cn(panel, 'space-y-3')}>
                    <SectionHeader title="How to fix it" />
                    <NextStep site={site} fix={check.fix} />
                </section>
            )}

            {packages.length > 0 && (
                <section className="space-y-2">
                    <SectionHeader title="Packages" />
                    <ul className={cn(panel, 'divide-y divide-zinc-200 py-1 dark:divide-zinc-700')}>
                        {packages.map((entry) => (
                            <li key={`${entry.name}-${entry.version}`} className="space-y-1 py-3 text-sm">
                                <p>
                                    <span className="font-medium text-zinc-800 dark:text-white">{entry.name}</span>{' '}
                                    <span className="text-zinc-500 dark:text-white/70">
                                        {entry.version}
                                        {entry.fixed_in && ` · fixed in ${entry.fixed_in}`}
                                    </span>
                                </p>
                                {entry.advisories.map((advisory) => (
                                    <div
                                        key={`${advisory.title}-${advisory.url}`}
                                        className="flex items-start justify-between gap-3"
                                    >
                                        <Text>
                                            {advisory.url ? (
                                                <TextLink href={advisory.url} target="_blank" rel="noreferrer">
                                                    {advisory.title}
                                                </TextLink>
                                            ) : (
                                                advisory.title
                                            )}
                                        </Text>
                                        <Badge variant={SEVERITIES[advisory.severity][0]} className="shrink-0">
                                            {SEVERITIES[advisory.severity][1]}
                                        </Badge>
                                    </div>
                                ))}
                            </li>
                        ))}
                    </ul>
                </section>
            )}

            {instructions && check?.fix?.step !== 'upstream' && check?.fix?.step !== 'deploy' && (
                <section className="space-y-2">
                    <SectionHeader title="Or have it fixed" />
                    <Text>Give this to your coding agent, such as Claude, in the app's repository.</Text>
                    <CopyBlock text={instructions} />
                </section>
            )}
        </AppLayout>
    );
}
