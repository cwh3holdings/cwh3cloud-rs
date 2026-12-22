import { Link, router, useForm } from '@inertiajs/react';
import { Eye, EyeOff, TriangleAlert, Undo2 } from 'lucide-react';
import { useState } from 'react';

import { Callout } from '@/components/callout';
import { AppLayout } from '@/components/layouts';
import { ServerUpdateFix } from '@/components/server-update';
import { SectionHeader, Text, TextLink } from '@/components/typography';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Label } from '@/components/ui/label';
import { Textarea } from '@/components/ui/textarea';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { timeAgo } from '@/lib/time';

type Setting = { key: string; value: string; managed: string | null };

type Version = { name: string; replaced_at: string | null };

type Props = {
    site: { name: string };
    is_console: boolean;
    reverted: string | null;
    contents: string | null;
    sha256: string | null;
    settings: Setting[] | null;
    versions: Version[];
    restoring: { version: Version; contents: string } | null;
};

function when(version: Version): string {
    return version.replaced_at ? timeAgo(version.replaced_at) : version.name;
}

function Editor({
    site,
    is_console,
    contents,
    sha256,
    settings,
    restoring,
    onSaved,
}: Props & { contents: string; sha256: string; onSaved: () => void }) {
    const form = useForm({ contents: restoring?.contents ?? contents, sha256, save_anyway: false });
    const managed = form.errors['managed' as keyof typeof form.errors]?.split(',') ?? [];
    const reasons = new Map((settings ?? []).map((setting) => [setting.key, setting.managed]));

    const save = (saveAnyway: boolean) => {
        form.transform((data) => ({ ...data, save_anyway: saveAnyway }));
        form.put(`/sites/${site.name}/environment`, { preserveScroll: true, preserveState: true, onSuccess: onSaved });
    };

    return (
        <form
            className="space-y-4"
            onSubmit={(event) => {
                event.preventDefault();
                save(managed.length > 0);
            }}
        >
            {restoring && (
                <Callout icon={<Undo2 />} heading={`The .env as it was before the change ${when(restoring.version)}`}>
                    Save it to put it back.
                </Callout>
            )}

            <div className="grid gap-2">
                <Label htmlFor="contents">.env</Label>
                <Textarea
                    id="contents"
                    rows={24}
                    spellCheck={false}
                    autoComplete="off"
                    className="font-mono text-xs"
                    value={form.data.contents}
                    aria-invalid={form.errors.contents ? true : undefined}
                    onChange={(event) => {
                        form.clearErrors();
                        form.setData('contents', event.target.value);
                    }}
                />
                {form.errors.contents && (
                    <p className="text-sm font-medium text-red-500 dark:text-red-400">{form.errors.contents}</p>
                )}
            </div>

            {managed.length > 0 && (
                <Callout variant="warning" icon={<TriangleAlert />} heading="This changes settings CWH3 Cloud wrote">
                    <ul className="mt-1 space-y-1">
                        {managed.map((key) => (
                            <li key={key}>
                                <span className="font-mono font-medium">{key}</span>
                                {reasons.get(key) ? `: ${reasons.get(key)}` : ''}
                            </li>
                        ))}
                    </ul>
                </Callout>
            )}

            <div className="flex flex-wrap items-center gap-3">
                <Button type="submit" disabled={form.processing}>
                    {managed.length > 0 ? 'Save anyway' : 'Save'}
                </Button>
                <Button variant="outline" asChild>
                    <Link href={`/sites/${site.name}/environment`}>Cancel</Link>
                </Button>
                <Text>
                    {is_console
                        ? "Saving checks that CWH3 Cloud can start with the new .env, keeps the current one as an earlier version, then restarts CWH3 Cloud. If it doesn't come back within 30 seconds, the current .env goes back by itself."
                        : 'Saving keeps the current .env as an earlier version, then restarts the Site so it reads the new one.'}
                </Text>
            </div>
        </form>
    );
}

function Settings({ settings, onEdit }: { settings: Setting[] | null; onEdit: () => void }) {
    const [showValues, setShowValues] = useState(false);

    return (
        <div className="space-y-3">
            <SectionHeader title="Settings">
                <div className="flex gap-2">
                    <Button variant="outline" size="sm" onClick={() => setShowValues(!showValues)}>
                        {showValues ? <EyeOff /> : <Eye />}
                        {showValues ? 'Hide values' : 'Show values'}
                    </Button>
                    <Button size="sm" onClick={onEdit}>
                        Edit
                    </Button>
                </div>
            </SectionHeader>

            {settings === null ? (
                <Callout variant="warning" icon={<TriangleAlert />} heading="The Site can't read the .env as it is now">
                    Edit it to fix it.
                </Callout>
            ) : settings.length === 0 ? (
                <Text>The .env is empty.</Text>
            ) : (
                <div className="overflow-x-auto rounded-xl border border-zinc-200 dark:border-zinc-700">
                    <table className="w-full text-sm">
                        <tbody className="divide-y divide-zinc-200 dark:divide-zinc-700">
                            {settings.map((setting, index) => (
                                <tr key={`${setting.key}-${index}`}>
                                    <td className="px-3 py-1.5 font-mono text-xs font-medium whitespace-nowrap">
                                        {setting.key}
                                        {setting.managed && (
                                            <Tooltip>
                                                <TooltipTrigger asChild>
                                                    <Badge variant="zinc" className="ms-1">
                                                        CWH3 Cloud
                                                    </Badge>
                                                </TooltipTrigger>
                                                <TooltipContent className="max-w-xs">{setting.managed}</TooltipContent>
                                            </Tooltip>
                                        )}
                                    </td>
                                    <td className="w-full px-3 py-1.5 font-mono text-xs break-all text-zinc-600 dark:text-zinc-300">
                                        {setting.value === '' ? (
                                            <span className="text-zinc-400">(empty)</span>
                                        ) : showValues ? (
                                            setting.value
                                        ) : (
                                            '••••••••'
                                        )}
                                    </td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                </div>
            )}
        </div>
    );
}

export default function Environment(props: Props) {
    const { site, is_console, reverted, contents, sha256, settings, versions, restoring } = props;
    const [editing, setEditing] = useState(restoring !== null);

    return (
        <AppLayout
            title="Environment"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {is_console
                        ? " · CWH3 Cloud's own .env: settings and secrets it reads when it runs. It is kept only on the server."
                        : " · The Site's .env: settings and secrets it reads when it runs. It is kept only on the server."}
                </>
            }
        >
            {reverted && (
                <Callout
                    variant="warning"
                    icon={<TriangleAlert />}
                    heading="The last change didn't start CWH3 Cloud, so the .env before it went back"
                >
                    The .env that failed is kept as an earlier version ({reverted}), so you can load it, fix it and save
                    it again.
                </Callout>
            )}
            {contents === null || sha256 === null ? (
                <Callout variant="warning" icon={<TriangleAlert />} heading="The .env couldn't be read">
                    The server didn't hand it over. If this Site is new, the Console may not be allowed to read it yet.{' '}
                    <ServerUpdateFix />
                </Callout>
            ) : editing ? (
                <Editor {...props} contents={contents} sha256={sha256} onSaved={() => setEditing(false)} />
            ) : (
                <div className="space-y-8">
                    <Settings settings={settings} onEdit={() => setEditing(true)} />

                    <div className="space-y-3">
                        <SectionHeader title="Earlier versions" />
                        {versions.length === 0 ? (
                            <Text>Each save keeps the .env it replaced here, up to the last 10.</Text>
                        ) : (
                            versions.map((version) => (
                                <div key={version.name} className="flex flex-wrap items-center gap-3 text-sm">
                                    <span>Before the change {when(version)}</span>
                                    <Text className="font-mono text-xs">{version.name}</Text>
                                    <Button
                                        variant="outline"
                                        size="sm"
                                        className="ms-auto"
                                        onClick={() =>
                                            router.get(`/sites/${site.name}/environment`, { restore: version.name })
                                        }
                                    >
                                        Put back…
                                    </Button>
                                </div>
                            ))
                        )}
                    </div>
                </div>
            )}
        </AppLayout>
    );
}
