import { Check, CircleAlert, LoaderCircle, X } from 'lucide-react';
import { Fragment } from 'react';

import { CopyBlock } from '@/components/copy-block';
import { Text, TextLink } from '@/components/typography';
import { timeAgo } from '@/lib/time';
import { cn } from '@/lib/utils';

/** How far a Domain has come, as the Console checked it (src/support/domain_progress.rs). */
export type DomainProgress = {
    domain: string;
    up: boolean;
    stage: string;
    tone: 'progress' | 'attention' | 'error' | 'ok';
    step: Step;
    label: string;
    detail: string | null;
    since: string | null;
    record: { kind: string; name: string; value: string | null } | null;
    /** How many seconds until it's worth asking again, or null once it's settled. */
    check_again: number | null;
};

type Step = 'dns' | 'certificate' | 'site';

const STEPS: [Step, string][] = [
    ['dns', 'DNS'],
    ['certificate', 'Certificate'],
    ['site', 'Answering'],
];

export const TONE_BADGES = { progress: 'blue', attention: 'amber', error: 'red', ok: 'green' } as const;

const TONE_TEXT = {
    progress: 'text-blue-600 dark:text-blue-400',
    attention: 'text-amber-600 dark:text-amber-400',
    error: 'text-red-600 dark:text-red-400',
    ok: '',
};

function ToneIcon({ tone }: { tone: DomainProgress['tone'] }) {
    const className = cn('size-3.5 shrink-0', TONE_TEXT[tone]);
    switch (tone) {
        case 'progress':
            return <LoaderCircle aria-hidden className={cn(className, 'animate-spin')} />;
        case 'attention':
            return <CircleAlert aria-hidden className={className} />;
        case 'error':
            return <X aria-hidden className={className} />;
        default:
            return <Check aria-hidden className="size-3.5 shrink-0 text-green-600 dark:text-green-400" />;
    }
}

/** DNS, certificate, answering: which are done, which one it's at and which are still to come. */
function Steps({ status }: { status: DomainProgress }) {
    const current = STEPS.findIndex(([step]) => step === status.step);

    return (
        <ol className="flex flex-wrap items-center gap-2 text-xs">
            {STEPS.map(([step, label], index) => (
                <Fragment key={step}>
                    {index > 0 && <li aria-hidden className="h-px w-4 bg-zinc-300 dark:bg-zinc-600" />}
                    <li
                        className={cn(
                            'flex items-center gap-1',
                            index === current ? cn('font-medium', TONE_TEXT[status.tone]) : 'text-zinc-500',
                        )}
                        aria-current={index === current ? 'step' : undefined}
                    >
                        {index <= current ? (
                            <ToneIcon tone={index === current ? status.tone : 'ok'} />
                        ) : (
                            <span aria-hidden className="size-2 rounded-full border border-zinc-400" />
                        )}
                        {label}
                        {index < current && <span className="sr-only"> done</span>}
                    </li>
                </Fragment>
            ))}
        </ol>
    );
}

/** What is happening or wrong, and the DNS record to add when a person has to. */
export function DomainProgressDetail({ status }: { status: DomainProgress }) {
    return (
        <>
            <Text className="text-xs">
                {status.detail}
                {status.since &&
                    ` ${status.tone === 'progress' ? 'Started' : status.stage === 'certificate_failed' ? 'Last try' : 'Added'} ${timeAgo(status.since)}.`}
            </Text>
            {status.record && (
                <dl className="grid grid-cols-[auto_1fr] items-center gap-x-4 gap-y-1 text-xs">
                    <dt className="text-zinc-500 dark:text-zinc-400">Type</dt>
                    <dd>{status.record.kind}</dd>
                    <dt className="text-zinc-500 dark:text-zinc-400">Name</dt>
                    <dd>
                        <CopyBlock text={status.record.name} />
                    </dd>
                    <dt className="text-zinc-500 dark:text-zinc-400">Value</dt>
                    <dd>
                        {status.record.value ? (
                            <CopyBlock text={status.record.value} />
                        ) : (
                            "The same IP address as the Console's Domain"
                        )}
                    </dd>
                </dl>
            )}
        </>
    );
}

export function DomainStatusRow({ status, linkClassName }: { status: DomainProgress; linkClassName?: string }) {
    const settled = status.tone === 'ok';

    return (
        <li className="space-y-1.5 text-sm" aria-live="polite">
            <div className="flex items-center gap-2">
                {settled ? (
                    <span className="size-2 shrink-0 rounded-full bg-green-500" />
                ) : (
                    <ToneIcon tone={status.tone} />
                )}
                {status.step === 'dns' ? (
                    // Opened too early, the visitor's own computer remembers that the Domain doesn't
                    // exist, and goes on saying so after it does.
                    <span className="truncate font-medium">{status.domain}</span>
                ) : (
                    <TextLink
                        href={`https://${status.domain}`}
                        target="_blank"
                        rel="noreferrer"
                        className={cn('truncate', linkClassName)}
                    >
                        {status.domain}
                    </TextLink>
                )}
                <Text className={cn('ms-auto shrink-0 text-xs', !settled && cn('font-medium', TONE_TEXT[status.tone]))}>
                    {status.label}
                </Text>
            </div>
            {!settled && (
                <div className={cn('space-y-1.5 ps-5', linkClassName)}>
                    <Steps status={status} />
                    <DomainProgressDetail status={status} />
                </div>
            )}
        </li>
    );
}

export function DomainStatusList({
    domains,
    linkClassName,
    note,
}: {
    domains: DomainProgress[];
    linkClassName?: string;
    /** Says under the list how often it is checked. */
    note?: boolean;
}) {
    return (
        <>
            <ul className="space-y-2">
                {domains.map((status) => (
                    <DomainStatusRow key={status.domain} status={status} linkClassName={linkClassName} />
                ))}
            </ul>
            {note && (
                <Text className="text-xs">
                    {domains.some((status) => status.check_again !== null)
                        ? 'This updates by itself every few seconds until every Domain answers.'
                        : 'Checked with a request to /up on each Domain over HTTPS, every minute while this page is open.'}
                </Text>
            )}
        </>
    );
}
