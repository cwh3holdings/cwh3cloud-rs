import { Text, TextLink } from '@/components/typography';
import { cn } from '@/lib/utils';

/** Whether a Domain answered /up over HTTPS, as the Console checked it. */
export type DomainStatus = {
    domain: string;
    up: boolean;
    status: number | null;
    milliseconds: number | null;
    /** When no answer came, which step failed. */
    problem: 'no_dns' | 'no_connection' | 'https' | 'timeout' | null;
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

/**
 * What went wrong, in words, for a Domain that isn't up. An answer with a status means DNS, the
 * connection and the certificate all worked, because the check verifies the certificate.
 */
function explain({ up, status, problem }: DomainStatus): string | null {
    if (up) {
        return null;
    }
    if (status !== null) {
        if (status >= 300 && status < 400) {
            return 'HTTPS works, but /up redirected instead of answering.';
        }
        if (status === 503) {
            return "HTTPS works, but the Site's app didn't answer, or answered 503 itself. Caddy answers 503 when the app isn't running.";
        }
        if (status >= 500) {
            return `HTTPS works, but the Site's app answered /up with an error (${status}).`;
        }
        return `HTTPS works, but the Site's app answered /up with ${status} instead of OK.`;
    }
    switch (problem) {
        case 'no_dns':
            return "The server's DNS lookup found no address for this Domain.";
        case 'no_connection':
            return 'The Domain has an address, but nothing there accepted a connection on port 443.';
        case 'https':
            return 'A connection opened, but HTTPS failed there, such as a missing certificate or one for another name.';
        case 'timeout':
            return 'No answer came within 5 seconds.';
        default:
            return 'No answer came.';
    }
}

export function DomainStatusRow({ status, linkClassName }: { status: DomainStatus; linkClassName?: string }) {
    const explanation = explain(status);

    return (
        <li className="space-y-0.5 text-sm">
            <div className="flex items-center gap-2">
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
            </div>
            {explanation && <Text className="ps-4 text-xs">{explanation}</Text>}
        </li>
    );
}
