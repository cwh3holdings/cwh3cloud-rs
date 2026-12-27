import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { AppLayout } from '@/components/layouts';
import { panel, SectionHeader, Text, TextLink } from '@/components/typography';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

type Check = { label: string; state: 'ok' | 'note' | 'problem'; detail: string; link: string | null };

type Props = {
    site_move: { id: number; site_name: string; from_console: string };
    state: 'waiting' | 'approved' | 'ended' | 'unreachable';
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

/** A Site on its way here: waiting for its own Console's approval, then whether it fits. */
export default function Show({ site_move, state, facts, checks }: Props) {
    const [checking, setChecking] = useState(false);
    const movePage = `https://${site_move.from_console}/sites/${site_move.site_name}/move`;
    const problems = checks.filter((check) => check.state === 'problem').length;

    useEffect(() => {
        if (state !== 'waiting') {
            return;
        }
        const timer = window.setInterval(() => router.reload(), 3000);

        return () => window.clearInterval(timer);
    }, [state]);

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
                        <Text>
                            Copying the Site over isn&apos;t built yet, so this is as far as a move goes for now.
                            Nothing has changed on either server.
                        </Text>
                    </div>
                )}

                <div className="flex flex-wrap gap-3">
                    {(state === 'approved' || state === 'unreachable') && (
                        <Button variant="outline" disabled={checking} onClick={checkAgain}>
                            {checking ? 'Checking…' : 'Check again'}
                        </Button>
                    )}
                    <Button variant="ghost" onClick={() => router.delete(`/moves/${site_move.id}`)}>
                        Cancel the move
                    </Button>
                </div>
            </div>
        </AppLayout>
    );
}
