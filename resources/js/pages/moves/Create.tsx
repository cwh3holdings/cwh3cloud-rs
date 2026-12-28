import { Form } from '@inertiajs/react';

import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { panel, SectionHeader, TextLink } from '@/components/typography';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

type Move = { id: number; site_name: string; from_console: string; switched_at: string | null };

/** Starts moving a Site here with the code its own Console made. */
export default function Create({ moves }: { moves: Move[] }) {
    return (
        <AppLayout
            title="Move a Site here"
            description="Brings over a Site from another CWH3 Cloud server in the same AWS account. On that server's Console, open the Site, choose Move to another server and make a move code. The Site keeps running there meanwhile."
        >
            {moves.length > 0 && (
                <div className={cn(panel, 'mb-6 max-w-lg space-y-3')}>
                    <SectionHeader title="Moves so far" />
                    <ul className="space-y-1 text-sm">
                        {moves.map((move) => (
                            <li key={move.id}>
                                <TextLink href={`/moves/${move.id}`}>{move.site_name}</TextLink> from{' '}
                                {move.from_console}
                                {move.switched_at && ', runs here now'}
                            </li>
                        ))}
                    </ul>
                </div>
            )}

            <Form action="/moves" method="post" className="max-w-lg space-y-6">
                {({ errors, processing }) => (
                    <>
                        <FormField
                            label="The other Console's address"
                            name="console"
                            placeholder="https://cloud.example.com"
                            autoComplete="off"
                            required
                            autoFocus
                            error={errors.console}
                        />
                        <FormField
                            label="Move code"
                            name="code"
                            autoComplete="off"
                            required
                            error={errors.code}
                            description="It works once, for one hour."
                        />
                        <Button type="submit" disabled={processing}>
                            Connect
                        </Button>
                    </>
                )}
            </Form>
        </AppLayout>
    );
}
