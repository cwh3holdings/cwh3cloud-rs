import { Text, TextLink } from '@/components/typography';
import { cn } from '@/lib/utils';

/** Whether a Domain answered /up over HTTPS, as the Console checked it. */
export type DomainStatus = {
    domain: string;
    up: boolean;
    status: number | null;
    milliseconds: number | null;
};

function describe({ up, status, milliseconds }: DomainStatus): string {
    if (status === null) {
        return 'Not answering';
    }
    if (up) {
        return milliseconds !== null ? `${milliseconds} ms` : 'Up';
    }
    return `Answers ${status}`;
}

export function DomainStatusRow({ status, linkClassName }: { status: DomainStatus; linkClassName?: string }) {
    return (
        <li className="flex items-center gap-2 text-sm">
            <span className={cn('size-2 shrink-0 rounded-full', status.up ? 'bg-green-500' : 'bg-red-500')} />
            <TextLink
                href={`https://${status.domain}`}
                target="_blank"
                rel="noreferrer"
                className={cn('truncate', linkClassName)}
            >
                {status.domain}
            </TextLink>
            <Text className="ms-auto shrink-0 text-xs">{describe(status)}</Text>
        </li>
    );
}
