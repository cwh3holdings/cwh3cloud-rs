import { CopyBlock } from '@/components/copy-block';
import { Text, TextLink } from '@/components/typography';

/** A domain email is sent from, as Amazon SES has it (src/support/site_email.rs). */
export type SendingDomain = {
    domain: string;
    identity: { verified: boolean; dkim_status: string; records: { name: string; value: string }[] } | null;
    /** Whether the Console adds its DKIM records itself. Otherwise a person has to. */
    is_in_route53: boolean;
};

/**
 * What a domain that Amazon SES hasn't verified is waiting for, with the DNS records to add where the
 * Console can't add them. Nothing once it's verified.
 */
export function DkimRecordsToAdd({ sending }: { sending: SendingDomain }) {
    const { domain, identity, is_in_route53 } = sending;
    if (!identity || identity.verified) {
        return null;
    }

    return (
        <div className="space-y-3">
            <Text className="text-sm">
                {is_in_route53
                    ? `The Console added the DNS records for ${domain} in Route 53. Amazon SES checks for them by itself, which can take a while.`
                    : `Add these ${identity.records.length} DNS records where the DNS of ${domain} is kept, since it isn't in this AWS account's Route 53. Amazon SES then finds them by itself, which can take a while. If your DNS provider adds the domain to the end of a name for you, leave that part out.`}
            </Text>
            {identity.dkim_status === 'FAILED' && (
                <Text className="text-sm">
                    Amazon SES looked for them for 72 hours and has stopped. Once they are in place, have it look again:
                    open{' '}
                    <TextLink
                        href={`https://us-east-1.console.aws.amazon.com/ses/home?region=us-east-1#/identities/${domain}`}
                        target="_blank"
                        rel="noreferrer"
                    >
                        {domain} in Amazon SES
                    </TextLink>{' '}
                    and choose Retry under its DKIM settings.
                </Text>
            )}
            {!is_in_route53 && (
                <ol className="space-y-3">
                    {identity.records.map((record) => (
                        <li key={record.name}>
                            <dl className="grid grid-cols-[auto_1fr] items-center gap-x-4 gap-y-1 text-xs">
                                <dt className="text-zinc-500 dark:text-zinc-400">Type</dt>
                                <dd>CNAME</dd>
                                <dt className="text-zinc-500 dark:text-zinc-400">Name</dt>
                                <dd>
                                    <CopyBlock text={record.name} />
                                </dd>
                                <dt className="text-zinc-500 dark:text-zinc-400">Value</dt>
                                <dd>
                                    <CopyBlock text={record.value} />
                                </dd>
                            </dl>
                        </li>
                    ))}
                </ol>
            )}
        </div>
    );
}
