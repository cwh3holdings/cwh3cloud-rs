import { Form } from '@inertiajs/react';

import { type AwsAccess, CheckAgain, CloudShellLink, CloudShellPaste } from '@/components/aws-paste';
import { Callout } from '@/components/callout';
import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { Text, TextLink } from '@/components/typography';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';

type Props = {
    console_name: string | null;
    domain: string | null;
    suggestion: string | null;
    has_aws_key: boolean;
    /** Null while the Console has no name or no AWS key. */
    aws: AwsAccess;
};

export default function ConsoleName({ console_name: name, domain, suggestion, has_aws_key, aws }: Props) {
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
                {name !== null && aws?.state === 'missing' && (
                    <Alert>
                        <AlertTitle>One paste in AWS is left</AlertTitle>
                        <AlertDescription className="space-y-3">
                            <p>
                                Until then the Console can&apos;t remove a Site&apos;s AWS user or CDN. Open{' '}
                                <CloudShellLink />, paste this and press Enter. It gives the Console&apos;s AWS user the
                                new name, and its key keeps working.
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

                <Form action="/server/name" method="put" className="w-full space-y-6">
                    {({ errors, processing }) => (
                        <>
                            <FormField
                                label="Name"
                                name="name"
                                defaultValue={name ?? ''}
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
                            <Button type="submit" disabled={processing}>
                                {processing ? 'Saving…' : name === null ? 'Name this Console' : 'Rename'}
                            </Button>
                        </>
                    )}
                </Form>

                <div className="space-y-2">
                    {name === null && domain !== null && (
                        <Text>
                            This Console goes by its domain, {domain}, in AWS. A name of its own stays the same if the
                            domain ever changes.
                        </Text>
                    )}
                    <Text>
                        Saving moves the label of the AWS users, buckets and CDNs this Console made to the new name,
                        then restarts the Console. Your Sites keep running, and their files and addresses stay as they
                        are.
                    </Text>
                </div>
            </div>
        </AppLayout>
    );
}
