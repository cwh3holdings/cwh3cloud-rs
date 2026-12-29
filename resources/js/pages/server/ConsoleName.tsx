import { Form, router } from '@inertiajs/react';
import { Loader2 } from 'lucide-react';
import { useEffect, useState } from 'react';

import { type AwsAccess, CheckAgain, CloudShellLink, CloudShellPaste } from '@/components/aws-paste';
import { Callout } from '@/components/callout';
import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { Text, TextLink } from '@/components/typography';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';

type Props = {
    console_name: string | null;
    /** The new name, while the Console still has to restart with it. */
    arriving: string | null;
    domain: string | null;
    suggestion: string | null;
    has_aws_key: boolean;
    /** Null while the Console has no name or no AWS key. */
    aws: AwsAccess;
};

/** How often the page asks whether the Console has restarted. */
const CHECK_MS = 1_500;

/**
 * Shown from saving a name until the Console has restarted with it. It asks with a plain request,
 * which can fail quietly while the Console restarts, then loads the page again.
 */
function Restarting({ name }: { name: string }) {
    useEffect(() => {
        const timer = window.setInterval(() => {
            fetch('/server/name/restarting', { headers: { accept: 'application/json' } })
                .then((response) => (response.ok ? response.json() : null))
                .then((answer: { restarting: boolean } | null) => {
                    if (answer?.restarting === false) {
                        router.reload();
                    }
                })
                .catch(() => undefined);
        }, CHECK_MS);

        return () => window.clearInterval(timer);
    }, []);

    return (
        <Callout icon={<Loader2 className="animate-spin" />} heading={`Restarting the Console as ${name}`}>
            The name is saved. This takes a few seconds, and this page then shows what is next.
        </Callout>
    );
}

export default function ConsoleName({ console_name: name, arriving, domain, suggestion, has_aws_key, aws }: Props) {
    // Once there is a name, the form stays away until someone asks for it.
    const [isChanging, setIsChanging] = useState(false);
    // Rename does nothing until the name is a different one.
    const [typed, setTyped] = useState(name ?? '');

    return (
        <AppLayout
            title="Console name"
            description={
                <>
                    <TextLink href="/sites/console">console</TextLink>
                    {' · What this Console marks its things in AWS with'}
                </>
            }
        >
            <div className="w-full max-w-lg space-y-8">
                {arriving !== null && <Restarting name={arriving} />}
                {arriving === null && name !== null && aws?.state === 'ready' && (
                    <Callout variant="success" heading={`Done. This Console is called ${name}`}>
                        Its Sites&apos; things in AWS carry the name, and nothing is left to do.
                    </Callout>
                )}
                {arriving === null && name !== null && aws?.state === 'missing' && (
                    <Alert>
                        <AlertTitle>This Console is called {name} now. One paste in AWS is left</AlertTitle>
                        <AlertDescription className="space-y-3">
                            <p>
                                Until then the Console can&apos;t remove a Site&apos;s AWS user or CDN. Open{' '}
                                <CloudShellLink />, paste this and press Enter. It updates the Console&apos;s
                                permissions in AWS to the new name, and its key keeps working.
                            </p>
                            <CloudShellPaste text={aws.paste} />
                            <CheckAgain only={['aws']} />
                        </AlertDescription>
                    </Alert>
                )}
                {aws?.state === 'unknown' && (
                    <Callout variant="warning" heading="AWS couldn't say whether the new name is in place there">
                        {aws.reason} Reload this page to ask again.
                    </Callout>
                )}

                {arriving === null && name !== null && !isChanging && (
                    <div className="space-y-3">
                        <Text>
                            {name} is what marks this Console&apos;s things in AWS. It stays the same if the
                            Console&apos;s domain changes.
                        </Text>
                        <Button
                            variant="outline"
                            size="sm"
                            onClick={() => {
                                setTyped(name);
                                setIsChanging(true);
                            }}
                        >
                            Change the name…
                        </Button>
                    </div>
                )}

                {arriving === null && (name === null || isChanging) && (
                    <>
                        <Form
                            action="/server/name"
                            method="put"
                            onSuccess={() => setIsChanging(false)}
                            className="w-full space-y-6"
                        >
                            {({ errors, processing }) => (
                                <>
                                    <FormField
                                        label="Name"
                                        name="name"
                                        defaultValue={name ?? ''}
                                        onChange={(event) => setTyped(event.target.value)}
                                        placeholder={suggestion ?? 'main-cloud'}
                                        required
                                        maxLength={32}
                                        autoComplete="off"
                                        spellCheck={false}
                                        description={
                                            has_aws_key
                                                ? 'Lowercase letters, digits and dashes. The Console checks that no other Console in your AWS account has it.'
                                                : "Lowercase letters, digits and dashes. Without an AWS key the Console can't check whether another Console has it."
                                        }
                                        error={errors.name}
                                    />
                                    <Button
                                        type="submit"
                                        disabled={processing || typed.trim().toLowerCase() === (name ?? '')}
                                    >
                                        {processing ? 'Saving…' : name === null ? 'Name this Console' : 'Rename'}
                                    </Button>
                                </>
                            )}
                        </Form>

                        <div className="space-y-2">
                            {name === null && domain !== null && (
                                <Text>
                                    This Console goes by its domain, {domain}, in AWS. A name of its own stays the same
                                    if the domain ever changes.
                                </Text>
                            )}
                            <Text>
                                Saving moves the label of the AWS users, buckets and CDNs this Console made to the new
                                name, then restarts the Console. Your Sites keep running, and their files and addresses
                                stay as they are.
                            </Text>
                        </div>
                    </>
                )}
            </div>
        </AppLayout>
    );
}
