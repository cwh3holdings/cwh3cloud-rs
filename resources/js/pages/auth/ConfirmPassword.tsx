import { Form, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { PasskeySignIn } from '@/components/passkey-sign-in';
import { SettingsLayout } from '@/components/settings-layout';
import { Heading, Subheading, TextLink } from '@/components/typography';
import { Button } from '@/components/ui/button';

const HEADING = 'Confirm password';
const SUBHEADING = 'This is a secure area of the application. Please confirm your password before continuing.';

/** The title and description of the page that is behind the password, from its address. */
function pageBehind(url: string): { title: string; description?: ReactNode } {
    const [, site, page] = url.match(/^\/sites\/([^/?]+)\/(environment|database\/data)/) ?? [];
    if (site) {
        return {
            title: page === 'environment' ? 'Environment' : 'Data',
            description: <TextLink href={`/sites/${site}`}>{site}</TextLink>,
        };
    }
    if (url.startsWith('/server/github')) {
        return { title: 'GitHub App', description: <TextLink href="/">Shared Server</TextLink> };
    }
    return { title: HEADING };
}

/** Asks for the password in the place of the page that needs it, with the Console still around it. */
export default function ConfirmPassword({ hasPasskey }: { hasPasskey: boolean }) {
    const { url } = usePage();

    const form = (
        <div className="max-w-sm">
            {hasPasskey && (
                <PasskeySignIn
                    optionsUrl="/passkeys/confirm/options"
                    submitUrl="/passkeys/confirm"
                    label="Confirm with passkey"
                    busyLabel="Confirming…"
                    separator="Or confirm with password"
                />
            )}
            <Form action="/confirm-password" method="post" className="flex flex-col gap-6">
                {({ errors, processing }) => (
                    <>
                        <FormField
                            label="Password"
                            name="password"
                            type="password"
                            autoComplete="current-password"
                            placeholder="Password"
                            autoFocus
                            required
                            error={errors.password}
                        />
                        <Button type="submit" disabled={processing} className="w-full">
                            Confirm
                        </Button>
                    </>
                )}
            </Form>
        </div>
    );

    if (url.startsWith('/settings/')) {
        return (
            <SettingsLayout heading={HEADING} subheading={SUBHEADING}>
                {form}
            </SettingsLayout>
        );
    }

    return (
        <AppLayout {...pageBehind(url)}>
            <section>
                <Heading>{HEADING}</Heading>
                <Subheading>{SUBHEADING}</Subheading>
                <div className="mt-5">{form}</div>
            </section>
        </AppLayout>
    );
}
