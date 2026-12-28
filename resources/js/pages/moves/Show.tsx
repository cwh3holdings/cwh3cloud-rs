import { Link, router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { AppLayout } from '@/components/layouts';
import { panel, SectionHeader, Text, TextLink } from '@/components/typography';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

type Check = { label: string; state: 'ok' | 'note' | 'problem'; detail: string; link: string | null };

type Status = 'queued' | 'running' | 'succeeded' | 'failed';

type Props = {
    site_move: {
        id: number;
        site_name: string;
        from_console: string;
        copy_status: Status | null;
        copy_output: string;
    };
    state: 'waiting' | 'approved' | 'ended' | 'unreachable' | 'copying';
    /** Whether the other Console lets this one copy the Site. */
    may_copy: boolean;
    has_trial_copy: boolean;
    /** How the trial copy's newest Deployment went. */
    deployment_status: Status | null;
    facts: { domains: string[]; repository: string; branch: string } | null;
    checks: Check[];
};

const CHECK_COLORS = { ok: 'green', note: 'amber', problem: 'red' } as const;
const CHECK_LABELS = { ok: 'OK', note: 'Note', problem: 'Fix first' };

function CheckList({ checks }: { checks: Check[] }) {
    return (
        <ul className="divide-y divide-zinc-200 text-sm dark:divide-zinc-700">
            {checks.map((check) => (
                <li key={check.label} className="flex items-start gap-3 py-3">
                    <div className="space-y-1">
                        <p className="font-medium text-zinc-800 dark:text-white">{check.label}</p>
                        <Text>
                            {check.detail}{' '}
                            {check.link && (
                                <TextLink href={check.link} target="_blank" rel="noreferrer">
                                    See the workflow
                                </TextLink>
                            )}
                        </Text>
                    </div>
                    <Badge variant={CHECK_COLORS[check.state]} className="ms-auto shrink-0">
                        {CHECK_LABELS[check.state]}
                    </Badge>
                </li>
            ))}
        </ul>
    );
}

function copyBadge(copy: Status | null, deployment: Status | null) {
    if (copy === 'failed' || (copy === 'succeeded' && deployment === 'failed')) {
        return <Badge variant="red">Failed</Badge>;
    }
    if (copy === 'queued' || copy === 'running') {
        return <Badge variant="blue">Copying</Badge>;
    }
    if (copy === 'succeeded') {
        return deployment === 'succeeded' ? (
            <Badge variant="green">Works here</Badge>
        ) : (
            <Badge variant="blue">Deploying</Badge>
        );
    }

    return null;
}

/** The trial copy: what it is, how making it went, and making or replacing it. */
function TrialCopy({
    site_move,
    may_copy,
    has_trial_copy,
    deployment_status,
    movePage,
    canCopy,
}: Pick<Props, 'site_move' | 'may_copy' | 'has_trial_copy' | 'deployment_status'> & {
    movePage: string;
    canCopy: boolean;
}) {
    const [starting, setStarting] = useState(false);
    const isCopying = site_move.copy_status === 'queued' || site_move.copy_status === 'running';
    const start = () =>
        router.post(
            `/moves/${site_move.id}/copy`,
            {},
            { preserveScroll: true, onStart: () => setStarting(true), onFinish: () => setStarting(false) },
        );

    return (
        <div className={cn(panel, 'space-y-3')}>
            <SectionHeader title="Trial copy">{copyBadge(site_move.copy_status, deployment_status)}</SectionHeader>
            <Text>
                A copy of the Site on this server, to see that it works before anything is switched. Visitors stay on{' '}
                {site_move.from_console}, and the copy&apos;s queue and scheduler stay off, so no job runs twice.
            </Text>
            {site_move.copy_output && (
                <pre className="max-h-96 overflow-auto rounded-lg bg-zinc-100 p-3 text-xs whitespace-pre-wrap dark:bg-zinc-900">
                    {site_move.copy_output}
                </pre>
            )}
            {!isCopying && !may_copy && (
                <Text>
                    It needs the Site&apos;s .env, database and files. Press Allow copying on{' '}
                    <TextLink href={movePage} target="_blank" rel="noreferrer">
                        its Move page
                    </TextLink>
                    , then check again.
                </Text>
            )}
            <div className="flex flex-wrap gap-3">
                {may_copy && (
                    <Button disabled={!canCopy || isCopying || starting} onClick={start}>
                        {has_trial_copy ? 'Copy it again' : 'Make a trial copy'}
                    </Button>
                )}
                {has_trial_copy && (
                    <>
                        <Button asChild variant="outline">
                            <Link href={`/sites/${site_move.site_name}`}>Open the copy</Link>
                        </Button>
                        {!isCopying && (
                            <Button asChild variant="ghost">
                                <Link href={`/sites/${site_move.site_name}/remove`}>Remove the copy…</Link>
                            </Button>
                        )}
                    </>
                )}
            </div>
        </div>
    );
}

/** A Site on its way here: waiting for its own Console's approval, whether it fits, then its trial copy. */
export default function Show({ site_move, state, facts, checks, may_copy, has_trial_copy, deployment_status }: Props) {
    const [checking, setChecking] = useState(false);
    const movePage = `https://${site_move.from_console}/sites/${site_move.site_name}/move`;
    const problems = checks.filter((check) => check.state === 'problem').length;

    const isDeploying = deployment_status === 'queued' || deployment_status === 'running';
    const isMoving = state === 'waiting' || state === 'copying' || isDeploying;

    useEffect(() => {
        if (!isMoving) {
            return;
        }
        const timer = window.setInterval(() => router.reload(), 3000);

        return () => window.clearInterval(timer);
    }, [isMoving]);

    const checkAgain = () => router.reload({ onStart: () => setChecking(true), onFinish: () => setChecking(false) });

    return (
        <AppLayout
            title={`Move ${site_move.site_name} here`}
            description={`From ${site_move.from_console}. It keeps running there as it is.`}
        >
            <div className="max-w-3xl space-y-6">
                {state === 'waiting' && (
                    <Alert>
                        <AlertTitle>Approve this server on the other Console</AlertTitle>
                        <AlertDescription>
                            <p>
                                AWS confirmed that both servers are in the same account. Open{' '}
                                <TextLink href={movePage} target="_blank" rel="noreferrer">
                                    {site_move.site_name}&apos;s Move page
                                </TextLink>{' '}
                                and press Approve. This page carries on by itself.
                            </p>
                        </AlertDescription>
                    </Alert>
                )}

                {state === 'ended' && (
                    <Alert>
                        <AlertTitle>This move has ended</AlertTitle>
                        <AlertDescription>
                            It was cancelled on the other Console or ran out of time. Cancel it here too, then start
                            again with a new move code.
                        </AlertDescription>
                    </Alert>
                )}

                {state === 'unreachable' && (
                    <Alert variant="destructive">
                        <AlertTitle>{site_move.from_console} didn&apos;t answer properly</AlertTitle>
                        <AlertDescription>Check that it is running, then try again.</AlertDescription>
                    </Alert>
                )}

                {facts && (
                    <div className={cn(panel, 'space-y-3')}>
                        <SectionHeader title="Can this server take it?">
                            <Badge variant={problems > 0 ? 'red' : 'green'}>
                                {problems > 0 ? `${problems} to fix first` : 'Yes'}
                            </Badge>
                        </SectionHeader>
                        <Text>
                            {facts.domains.join(', ')} · {facts.repository} · {facts.branch}
                        </Text>
                        <CheckList checks={checks} />
                    </div>
                )}

                {(state === 'approved' || state === 'copying' || has_trial_copy) && (
                    <TrialCopy
                        site_move={site_move}
                        may_copy={may_copy}
                        has_trial_copy={has_trial_copy}
                        deployment_status={deployment_status}
                        movePage={movePage}
                        canCopy={state === 'approved' && problems === 0}
                    />
                )}

                {state === 'approved' && (
                    <Text>Switching visitors over isn&apos;t built yet, so a trial copy is as far as a move goes.</Text>
                )}

                <div className="flex flex-wrap gap-3">
                    {(state === 'approved' || state === 'unreachable') && (
                        <Button variant="outline" disabled={checking} onClick={checkAgain}>
                            {checking ? 'Checking…' : 'Check again'}
                        </Button>
                    )}
                    {!has_trial_copy && state !== 'copying' && (
                        <Button variant="ghost" onClick={() => router.delete(`/moves/${site_move.id}`)}>
                            Cancel the move
                        </Button>
                    )}
                </div>
            </div>
        </AppLayout>
    );
}
