import { Form } from '@inertiajs/react';

import { FormField } from '@/components/form-field';
import { SettingsLayout } from '@/components/settings-layout';
import { Heading, Text } from '@/components/typography';
import {
    AlertDialog,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
    AlertDialogTrigger,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';

interface Props {
    user_name: string;
    email: string;
    only_account: boolean;
}

function DeleteAccount({ onlyAccount }: { onlyAccount: boolean }) {
    return (
        <div className="space-y-4 rounded-lg border border-red-100 bg-red-50 p-4 dark:border-red-200/10 dark:bg-red-700/10">
            <div className="space-y-1">
                <Heading>Delete account</Heading>
                <Text>
                    {onlyAccount
                        ? "This is the Console's only account, so it can't be deleted: nobody could sign in afterwards. Create another account on the server with users:create first."
                        : 'Deletes your account and signs you out. Sites, their Deployments and agent tokens stay, since they belong to the Console. Apps you connected to the MCP server lose access.'}
                </Text>
            </div>
            <AlertDialog>
                <AlertDialogTrigger asChild>
                    <Button variant="destructive" disabled={onlyAccount}>
                        Delete account
                    </Button>
                </AlertDialogTrigger>
                <AlertDialogContent>
                    <Form action="/settings/profile" method="delete" resetOnError className="space-y-6">
                        {({ errors, processing }) => (
                            <>
                                <AlertDialogHeader>
                                    <AlertDialogTitle>Are you sure you want to delete your account?</AlertDialogTitle>
                                    <AlertDialogDescription>
                                        This can&apos;t be undone. Enter your password to confirm.
                                    </AlertDialogDescription>
                                </AlertDialogHeader>
                                <FormField
                                    label="Password"
                                    name="password"
                                    type="password"
                                    required
                                    autoComplete="current-password"
                                    error={errors.password}
                                />
                                <AlertDialogFooter>
                                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                                    <Button type="submit" variant="destructive" disabled={processing}>
                                        Delete account
                                    </Button>
                                </AlertDialogFooter>
                            </>
                        )}
                    </Form>
                </AlertDialogContent>
            </AlertDialog>
        </div>
    );
}

export default function Profile({ user_name, email, only_account }: Props) {
    return (
        <SettingsLayout heading="Profile" subheading="Update your name and email address">
            <Form action="/settings/profile" method="put" className="my-6 w-full space-y-6">
                {({ errors, processing }) => (
                    <>
                        <FormField
                            label="Name"
                            name="name"
                            type="text"
                            defaultValue={user_name}
                            required
                            autoFocus
                            autoComplete="name"
                            error={errors.name}
                        />
                        <FormField
                            label="Email"
                            name="email"
                            type="email"
                            defaultValue={email}
                            required
                            autoComplete="email"
                            description="You sign in with this address."
                            error={errors.email}
                        />
                        <Button type="submit" disabled={processing}>
                            Save
                        </Button>
                    </>
                )}
            </Form>
            <DeleteAccount onlyAccount={only_account} />
        </SettingsLayout>
    );
}
