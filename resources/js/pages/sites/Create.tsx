import { Form } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { TextLink } from '@/components/typography';
import { Button } from '@/components/ui/button';
import { Label } from '@/components/ui/label';

const KINDS = [
    {
        value: 'rust',
        name: 'Laravel Rust',
        description: 'A Laravel Rust app. It is deployed as soon as the Site is set up.',
    },
    {
        value: 'php',
        name: 'Laravel PHP',
        description: 'A Laravel app on PHP 8.5. It is deployed as soon as the Site is set up.',
    },
];

type Kind = 'rust' | 'php';

/** What the Console found in a repository, as `GET /repositories/kind` answers. */
type RepositoryCheck = {
    kind: Kind | null;
    /** Why the Console can't tell what the Site runs, so it has to ask. */
    question: string | null;
    /** Why the repository can't be read. */
    problem: string | null;
};

/** The server's own rules for these fields, so half-typed names aren't looked up. */
const REPOSITORY = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;
const BRANCH = /^[A-Za-z0-9._/-]{1,100}$/;

/** How long to wait after the last keystroke before asking GitHub, so typing doesn't ask once a letter. */
const CHECK_DELAY_MS = 400;

const UNCHECKED: RepositoryCheck = {
    kind: null,
    question: null,
    problem: "The Console couldn't look at this repository just now. Press Create Site to try again.",
};

/**
 * Asks the Console what a repository holds, once its name and branch look complete. `recheck` asks
 * again about the same one.
 */
function useRepositoryCheck(repository: string, branch: string) {
    const [checked, setChecked] = useState<{
        key: string;
        answer: RepositoryCheck;
    } | null>(null);
    const [attempt, setAttempt] = useState(0);
    const isComplete = REPOSITORY.test(repository) && BRANCH.test(branch);
    const key = `${repository} ${branch} ${attempt}`;

    useEffect(() => {
        if (!isComplete) {
            return;
        }
        const controller = new AbortController();
        const timer = window.setTimeout(() => {
            fetch(`/repositories/kind?${new URLSearchParams({ repository, branch })}`, {
                headers: { accept: 'application/json' },
                signal: controller.signal,
            })
                .then((response) => (response.ok ? response.json() : UNCHECKED))
                .then((answer: RepositoryCheck) => setChecked({ key, answer }))
                .catch(() => {
                    if (!controller.signal.aborted) {
                        setChecked({ key, answer: UNCHECKED });
                    }
                });
        }, CHECK_DELAY_MS);

        return () => {
            controller.abort();
            window.clearTimeout(timer);
        };
    }, [repository, branch, isComplete, key]);

    const answer = isComplete && checked?.key === key ? checked.answer : null;

    return {
        answer,
        isChecking: isComplete && !answer,
        recheck: () => setAttempt((count) => count + 1),
    };
}

/** What the Site will run: what its repository holds, or a choice when the Console can't tell. */
function KindField({
    answer,
    isChecking,
    error,
}: {
    answer: RepositoryCheck | null;
    isChecking: boolean;
    error?: string;
}) {
    const found = KINDS.find((kind) => kind.value === answer?.kind);

    if (answer?.question) {
        return (
            <fieldset className="grid gap-2">
                <Label asChild className="leading-tight">
                    <legend>What it runs</legend>
                </Label>
                <p className="text-sm text-zinc-500 dark:text-white/60">
                    {answer.question} Choose it here. It can't be changed later.
                </p>
                <div className="grid gap-3 sm:grid-cols-2">
                    {KINDS.map((kind) => (
                        <label
                            key={kind.value}
                            className="flex cursor-pointer items-start gap-3 rounded-lg border p-3 has-checked:border-primary has-focus-visible:ring-2 has-focus-visible:ring-ring"
                        >
                            <input
                                type="radio"
                                name="kind"
                                value={kind.value}
                                required
                                className="mt-0.5 size-4 shrink-0 accent-primary outline-none"
                            />
                            <span className="grid gap-1">
                                <span className="text-sm font-medium">{kind.name}</span>
                                <span className="text-sm text-zinc-500 dark:text-white/60">{kind.description}</span>
                            </span>
                        </label>
                    ))}
                </div>
                {error && <p className="text-sm font-medium text-red-500 dark:text-red-400">{error}</p>}
            </fieldset>
        );
    }

    return (
        <div className="grid gap-2" aria-live="polite">
            <p className="text-sm leading-tight font-medium">What it runs</p>
            {found ? (
                <div className="grid gap-1 rounded-lg border p-3">
                    <input type="hidden" name="kind" value={found.value} />
                    <p className="text-sm font-medium">{found.name}</p>
                    <p className="text-sm text-zinc-500 dark:text-white/60">
                        {found.description} The Console found this in the repo. It can't be changed later.
                    </p>
                </div>
            ) : (
                <p className="text-sm text-zinc-500 dark:text-white/60">
                    {isChecking ? 'Checking the repo with GitHub…' : 'The Console works this out from the repo.'}
                </p>
            )}
            {error && <p className="text-sm font-medium text-red-500 dark:text-red-400">{error}</p>}
        </div>
    );
}

export default function Create() {
    const [repository, setRepository] = useState('');
    const [branch, setBranch] = useState('main');
    const { answer, isChecking, recheck } = useRepositoryCheck(repository.trim(), branch.trim());

    return (
        <AppLayout
            title="Create a Site"
            description="Sets it up on the Shared Server (Linux user, database, HTTPS, .env). Its Domain gets an A record in Route 53 when the Console has an AWS key; otherwise point its DNS at the server yourself."
        >
            <Form
                action="/sites"
                method="post"
                onError={(errors) => (errors.kind || errors.repository) && recheck()}
                className="max-w-lg space-y-6"
            >
                {({ errors, processing }) => (
                    <>
                        <FormField
                            label="Site name"
                            name="name"
                            placeholder="myapp"
                            autoComplete="off"
                            required
                            autoFocus
                            error={errors.name}
                            description="Used for its Linux user and database. Can't be changed later."
                        />
                        <FormField
                            label="Domain"
                            name="domain"
                            placeholder="api.example.com"
                            autoComplete="off"
                            required
                            error={errors.domain}
                        />
                        <FormField
                            label="GitHub repo"
                            name="repository"
                            placeholder="cwh3holdings/myapp-api"
                            autoComplete="off"
                            required
                            value={repository}
                            onChange={(event) => setRepository(event.target.value)}
                            error={answer?.problem ?? errors.repository}
                        />
                        <FormField
                            label="Branch"
                            name="branch"
                            autoComplete="off"
                            required
                            value={branch}
                            onChange={(event) => setBranch(event.target.value)}
                            error={errors.branch}
                        />
                        <KindField answer={answer} isChecking={isChecking} error={errors.kind} />
                        <Button type="submit" disabled={processing || isChecking}>
                            Create Site
                        </Button>
                    </>
                )}
            </Form>

            <p className="mt-10 max-w-lg text-sm text-muted-foreground">
                Already running on another CWH3 Cloud server? <TextLink href="/moves/create">Move a Site here</TextLink>
            </p>

            <details className="mt-4 max-w-lg">
                <summary className="cursor-pointer text-sm text-muted-foreground">
                    Connect a Site that was created on the server by hand
                </summary>
                <Form action="/sites/connect" method="post" errorBag="connect" className="mt-4 space-y-6">
                    {({ errors, processing }) => (
                        <>
                            <FormField
                                label="Site name on the server"
                                name="name"
                                placeholder="myapp"
                                autoComplete="off"
                                required
                                error={errors.name}
                                description="The Console reads the Site's Domains, port and live Release from the server. A Site that is already running isn't deployed again."
                            />
                            <FormField
                                label="GitHub repo"
                                name="repository"
                                placeholder="example/myapp"
                                autoComplete="off"
                                required
                                error={errors.repository}
                            />
                            <FormField
                                label="Branch"
                                name="branch"
                                defaultValue="main"
                                autoComplete="off"
                                required
                                error={errors.branch}
                            />
                            <Button type="submit" variant="outline" disabled={processing}>
                                Connect
                            </Button>
                        </>
                    )}
                </Form>
            </details>
        </AppLayout>
    );
}
