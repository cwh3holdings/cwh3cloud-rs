import { Link, router } from '@inertiajs/react';
import { Loader2 } from 'lucide-react';
import { useEffect, useState } from 'react';

import { type AwsAccess, CheckAgain, CloudShellLink, CloudShellPaste } from '@/components/aws-paste';
import { CopyBlock } from '@/components/copy-block';
import { AppLayout } from '@/components/layouts';
import { panel, SectionHeader, Text, TextLink } from '@/components/typography';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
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
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

type Check = {
    label: string;
    state: 'ok' | 'note' | 'waiting' | 'problem';
    detail: string;
    link: { label: string; url: string } | null;
    /** A file to add to the repo. */
    file: { path: string; content: string } | null;
};

type Status = 'queued' | 'running' | 'succeeded' | 'failed';

type SwitchStep = 'copy' | 'deploy' | 'dns' | 'certificate' | 'settle';

type Props = {
    site_move: {
        id: number;
        site_name: string;
        from_console: string;
        copy_status: Status | null;
        copy_output: string;
        switch_status: Status | null;
        switch_step: SwitchStep | null;
        switch_output: string;
        switched_at: string | null;
        key_status: Status | null;
        key_output: string;
        copy_removed_at: string | null;
    };
    state: 'waiting' | 'approved' | 'ended' | 'unreachable' | 'copying' | 'switching' | 'switched';
    /** Whether the other Console lets this one copy the Site. */
    may_copy: boolean;
    has_trial_copy: boolean;
    /** Whether the Site that moved here has an IAM user, whose key the copy left on the other server has too. */
    has_aws_key: boolean;
    /** How the trial copy's newest Deployment went. */
    deployment_status: Status | null;
    facts: { domains: string[]; repository: string; branch: string } | null;
    checks: Check[];
    /** What switching needs. Only there once the trial copy works. */
    switch_over: { aws: AwsAccess; problem: string | null } | null;
};

const CHECK_COLORS = { ok: 'green', note: 'amber', waiting: 'blue', problem: 'red' } as const;
const CHECK_LABELS = { ok: 'OK', note: 'Note', waiting: 'Verifying', problem: 'Fix first' };

function CheckList({ checks }: { checks: Check[] }) {
    return (
        <ul className="divide-y divide-zinc-200 text-sm dark:divide-zinc-700">
            {checks.map((check) => (
                <li key={check.label} className="flex items-start gap-3 py-3">
                    <div className="space-y-1">
                        <p className="font-medium text-zinc-800 dark:text-white">{check.label}</p>
                        <Text>{check.detail}</Text>
                        {check.link && (
                            <Button
                                asChild
                                size="sm"
                                variant={check.file || check.link.label === 'Merge the update' ? 'default' : 'outline'}
                                className="mt-2"
                            >
                                <a href={check.link.url} target="_blank" rel="noreferrer">
                                    {check.link.label}
                                </a>
                            </Button>
                        )}
                        {check.file && (
                            <details className="pt-2">
                                <summary className="cursor-pointer text-muted-foreground">
                                    Or add {check.file.path} yourself
                                </summary>
                                <CopyBlock text={check.file.content} />
                            </details>
                        )}
                    </div>
                    <Badge variant={CHECK_COLORS[check.state]} className="ms-auto shrink-0">
                        {check.state === 'waiting' && <Loader2 className="animate-spin" />}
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

const SWITCH_STEPS: Record<SwitchStep, string> = {
    copy: 'Pausing the Site and copying it one last time…',
    deploy: 'Deploying the last copy…',
    dns: 'Pointing its main Domain here…',
    certificate: 'Getting its HTTPS certificate…',
    settle: 'It runs here. Finishing up…',
};

/** Switching visitors over: what it does, what it still needs, and how it went. */
function SwitchOver({
    site_move,
    switch_over,
    canSwitch,
}: Pick<Props, 'site_move' | 'switch_over'> & { canSwitch: boolean }) {
    const [starting, setStarting] = useState(false);
    const { switch_status: status, switched_at } = site_move;
    const isSwitching = status === 'running';
    const start = () =>
        router.post(
            `/moves/${site_move.id}/switch`,
            {},
            { preserveScroll: true, onStart: () => setStarting(true), onFinish: () => setStarting(false) },
        );
    const aws = switch_over?.aws ?? null;

    return (
        <div className={cn(panel, 'space-y-3')}>
            <SectionHeader title="Switch visitors over">
                {isSwitching && <Badge variant="blue">Switching</Badge>}
                {!isSwitching && switched_at && (
                    <Badge variant={status === 'failed' ? 'amber' : 'green'}>
                        {status === 'failed' ? 'Runs here, not finished' : 'Runs here'}
                    </Badge>
                )}
                {status === 'failed' && !switched_at && <Badge variant="red">Failed</Badge>}
            </SectionHeader>

            {!switched_at && !isSwitching && (
                <Text>
                    Visitors see that the Site is back in a minute while its data is copied one last time, which takes
                    about as long as the trial copy did. If anything goes wrong before it runs here, it goes back online
                    on {site_move.from_console} by itself. What you changed in the trial copy, its .env included, is
                    replaced.
                </Text>
            )}
            {isSwitching && site_move.switch_step && <Text>{SWITCH_STEPS[site_move.switch_step]}</Text>}
            {switched_at && !isSwitching && (
                <Text>
                    {site_move.site_name} runs on this server now.
                    {!site_move.copy_removed_at &&
                        ` Its old copy is still on ${site_move.from_console}, which passes on visitors who still go there.`}
                </Text>
            )}
            {site_move.switch_output && (
                <pre className="max-h-96 overflow-auto rounded-lg bg-zinc-100 p-3 text-xs whitespace-pre-wrap dark:bg-zinc-900">
                    {site_move.switch_output}
                </pre>
            )}

            {switch_over?.problem && <Text>{switch_over.problem}</Text>}
            {aws && aws.state !== 'ready' && (
                <Alert>
                    <AlertTitle>
                        {aws.state === 'missing'
                            ? "The Console may not change a Domain's DNS record yet."
                            : "AWS couldn't say whether the Console may change a Domain's DNS record."}
                    </AlertTitle>
                    <AlertDescription className="space-y-3">
                        {aws.state === 'missing' ? (
                            <>
                                <p>
                                    To allow it, open <CloudShellLink />, paste this and press Enter. You do this once
                                    for this server, and it covers removing Sites too.
                                </p>
                                <CloudShellPaste text={aws.paste} />
                            </>
                        ) : (
                            <p>{aws.reason}</p>
                        )}
                        <CheckAgain only={['switch_over']} />
                    </AlertDescription>
                </Alert>
            )}

            {switch_over && (
                <AlertDialog>
                    <AlertDialogTrigger asChild>
                        <Button
                            disabled={!canSwitch || switch_over.problem !== null || aws?.state !== 'ready' || starting}
                        >
                            Switch over…
                        </Button>
                    </AlertDialogTrigger>
                    <AlertDialogContent>
                        <AlertDialogHeader>
                            <AlertDialogTitle>Switch {site_move.site_name} over now?</AlertDialogTitle>
                            <AlertDialogDescription>
                                The Site is paused until it runs here. Once it does, this Console can&apos;t switch it
                                back, because its data changes here.
                            </AlertDialogDescription>
                        </AlertDialogHeader>
                        <AlertDialogFooter>
                            <AlertDialogCancel>Cancel</AlertDialogCancel>
                            <AlertDialogAction onClick={start}>Switch over</AlertDialogAction>
                        </AlertDialogFooter>
                    </AlertDialogContent>
                </AlertDialog>
            )}
            {switched_at && (
                <div className="flex flex-wrap gap-3">
                    {status === 'failed' && (
                        <Button disabled={starting} onClick={start}>
                            Try the rest again
                        </Button>
                    )}
                    <Button asChild variant="outline">
                        <Link href={`/sites/${site_move.site_name}`}>Open the Site</Link>
                    </Button>
                </div>
            )}
        </div>
    );
}

/** What is left once the Site runs here: a new AWS key, then removing the copy on the other server. */
function Finish({ site_move, has_aws_key }: Pick<Props, 'site_move' | 'has_aws_key'>) {
    const [starting, setStarting] = useState(false);
    const isRenewing = site_move.key_status === 'running';
    const isRenewed = site_move.key_status === 'succeeded';
    const isRemoved = site_move.copy_removed_at !== null;
    const isFinished = isRemoved && (isRenewed || !has_aws_key);
    const start = () =>
        router.post(
            `/moves/${site_move.id}/key`,
            {},
            { preserveScroll: true, onStart: () => setStarting(true), onFinish: () => setStarting(false) },
        );

    return (
        <div className={cn(panel, 'space-y-3')}>
            <SectionHeader title="Finish the move">
                {isFinished && <Badge variant="green">Finished</Badge>}
            </SectionHeader>
            <Text>
                {isFinished
                    ? `Nothing is left to do. ${site_move.site_name} only runs here now.`
                    : `Do this once you've seen that ${site_move.site_name} works here. After it, the Site can't go back to ${site_move.from_console}.`}
            </Text>
            <ol className="divide-y divide-zinc-200 text-sm dark:divide-zinc-700">
                {has_aws_key && (
                    <li className="flex items-start gap-3 py-3">
                        <div className="space-y-1">
                            <p className="font-medium text-zinc-800 dark:text-white">Give it a new AWS key</p>
                            <Text>
                                The old copy has the same key for the Site&apos;s files and email. This gives the Site
                                here a new one, restarts it, and deletes the old key.
                            </Text>
                            {site_move.key_output && <Text>{site_move.key_output}</Text>}
                            {!isRenewed && (
                                <Button size="sm" className="mt-2" disabled={isRenewing || starting} onClick={start}>
                                    {site_move.key_status === 'failed' ? 'Try again' : 'Make a new key'}
                                </Button>
                            )}
                        </div>
                        {isRenewing && (
                            <Badge variant="blue" className="ms-auto shrink-0">
                                <Loader2 className="animate-spin" />
                                Working
                            </Badge>
                        )}
                        {isRenewed && (
                            <Badge variant="green" className="ms-auto shrink-0">
                                Done
                            </Badge>
                        )}
                        {site_move.key_status === 'failed' && (
                            <Badge variant="red" className="ms-auto shrink-0">
                                Failed
                            </Badge>
                        )}
                    </li>
                )}
                <li className="flex items-start gap-3 py-3">
                    <div className="space-y-1">
                        <p className="font-medium text-zinc-800 dark:text-white">Remove the old copy</p>
                        {isRemoved ? (
                            <Text>It is gone from {site_move.from_console}.</Text>
                        ) : (
                            <>
                                <Text>
                                    On {site_move.from_console}, open the Site and choose Remove the old copy. It only
                                    removes what is on that server.
                                </Text>
                                <Button asChild size="sm" variant="outline" className="mt-2">
                                    <a
                                        href={`https://${site_move.from_console}/sites/${site_move.site_name}`}
                                        target="_blank"
                                        rel="noreferrer"
                                    >
                                        Open it on {site_move.from_console}
                                    </a>
                                </Button>
                            </>
                        )}
                    </div>
                    {isRemoved && (
                        <Badge variant="green" className="ms-auto shrink-0">
                            Done
                        </Badge>
                    )}
                </li>
            </ol>
        </div>
    );
}

/** A Site on its way here: waiting for its own Console's approval, whether it fits, then its trial copy. */
export default function Show({
    site_move,
    state,
    facts,
    checks,
    may_copy,
    has_trial_copy,
    has_aws_key,
    deployment_status,
    switch_over,
}: Props) {
    const [checking, setChecking] = useState(false);
    const movePage = `https://${site_move.from_console}/sites/${site_move.site_name}/move`;
    const problems = checks.filter((check) => check.state === 'problem').length;
    const isVerifying = checks.some((check) => check.state === 'waiting');
    const isBlocked = problems > 0 || isVerifying;

    const isDeploying = deployment_status === 'queued' || deployment_status === 'running';
    const isMoving =
        state === 'waiting' ||
        state === 'copying' ||
        state === 'switching' ||
        isDeploying ||
        site_move.key_status === 'running';

    // GitHub takes a few minutes to build.
    const waitsForBuild = checks.some(
        (check) => check.label === 'Build' && (check.state === 'waiting' || check.state === 'problem'),
    );
    const interval = isMoving ? 3000 : waitsForBuild ? 15000 : null;

    useEffect(() => {
        if (interval === null) {
            return;
        }
        const timer = window.setInterval(() => router.reload(), interval);

        return () => window.clearInterval(timer);
    }, [interval]);

    const checkAgain = () => router.reload({ onStart: () => setChecking(true), onFinish: () => setChecking(false) });

    return (
        <AppLayout
            title={`Move ${site_move.site_name} here`}
            description={
                site_move.switched_at
                    ? `From ${site_move.from_console}. It runs here now.`
                    : `From ${site_move.from_console}. It keeps running there until you switch it over.`
            }
        >
            <div className="max-w-3xl space-y-6">
                {state === 'switched' && site_move.switch_status === 'succeeded' && (
                    <Finish site_move={site_move} has_aws_key={has_aws_key} />
                )}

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
                            <Badge variant={problems > 0 ? 'red' : isVerifying ? 'blue' : 'green'}>
                                {problems > 0 ? `${problems} to fix first` : isVerifying ? 'Verifying' : 'Yes'}
                            </Badge>
                        </SectionHeader>
                        <Text>
                            {facts.domains.join(', ')} · {facts.repository} · {facts.branch}
                        </Text>
                        <CheckList checks={checks} />
                    </div>
                )}

                {state !== 'switching' && (state === 'approved' || state === 'copying' || has_trial_copy) && (
                    <TrialCopy
                        site_move={site_move}
                        may_copy={may_copy}
                        has_trial_copy={has_trial_copy}
                        deployment_status={deployment_status}
                        movePage={movePage}
                        canCopy={state === 'approved' && !isBlocked}
                    />
                )}

                {(switch_over || site_move.switch_status) && (
                    <SwitchOver
                        site_move={site_move}
                        switch_over={switch_over}
                        canSwitch={state === 'approved' && !isBlocked && may_copy}
                    />
                )}

                <div className="flex flex-wrap gap-3">
                    {(state === 'approved' || state === 'unreachable') && (
                        <Button variant="outline" disabled={checking} onClick={checkAgain}>
                            {checking ? 'Checking…' : 'Check again'}
                        </Button>
                    )}
                    {!has_trial_copy && !site_move.switched_at && state !== 'copying' && state !== 'switching' && (
                        <Button variant="ghost" onClick={() => router.delete(`/moves/${site_move.id}`)}>
                            Cancel the move
                        </Button>
                    )}
                </div>
            </div>
        </AppLayout>
    );
}
