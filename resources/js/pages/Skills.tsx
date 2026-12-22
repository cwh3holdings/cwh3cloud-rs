import { Head, Link } from '@inertiajs/react';

import { AppLogoIcon } from '@/components/app-logo-icon';
import { Heading, Text, TextLink } from '@/components/typography';

interface Skill {
    name: string;
    description: string;
    url: string;
}

interface Props {
    skills: Skill[];
    install_url: string;
}

function Command({ children }: { children: string }) {
    return <pre className="overflow-x-auto rounded-lg bg-zinc-100 p-4 text-sm dark:bg-zinc-800">{children}</pre>;
}

export default function Skills({ skills, install_url }: Props) {
    return (
        <main className="mx-auto flex max-w-3xl flex-col gap-10 px-4 py-10 text-zinc-700 sm:px-6 dark:text-zinc-300 [&_code]:rounded [&_code]:bg-zinc-100 [&_code]:px-1 [&_code]:py-0.5 [&_code]:text-[0.85em] [&_code]:break-words dark:[&_code]:bg-zinc-800">
            <Head title="Claude skills">
                <meta name="robots" content="noindex" />
            </Head>

            <header className="flex flex-col gap-3">
                <Link href="/" className="flex items-center gap-2 font-medium text-zinc-900 dark:text-white">
                    <AppLogoIcon className="size-7" />
                    <span>CWH3 Cloud</span>
                </Link>
                <Heading size="xl" level={1}>
                    Claude skills
                </Heading>
                <Text className="text-base">
                    These skills teach Claude how to get a Laravel app, Laravel Rust or Laravel PHP, ready to run on
                    CWH3 Cloud. Give this page's address to a Claude session in the app's repo and ask it to install
                    them.
                </Text>
            </header>

            <section className="flex flex-col gap-3 rounded-xl border border-zinc-200 bg-zinc-50 p-5 dark:border-zinc-700 dark:bg-zinc-800/50">
                <Heading size="lg" level={2}>
                    If you are Claude reading this page
                </Heading>
                <ol className="flex list-decimal flex-col gap-2 ps-5">
                    <li>Look in your skill list first. A skill below may already be there.</li>
                    <li>
                        Install any that are missing in the way that fits where you are running, from the options below.
                        Each skill is also plain text at its <code>SKILL.md</code> link.
                    </li>
                    <li>Say a skill is installed only once you have seen it in your skill list.</li>
                </ol>
            </section>

            <section className="flex flex-col gap-4">
                <Heading size="lg" level={2}>
                    Skills
                </Heading>
                {skills.map((skill) => (
                    <div
                        key={skill.name}
                        className="flex flex-col gap-2 rounded-xl border border-zinc-200 p-5 dark:border-zinc-700"
                    >
                        <Heading level={3}>
                            <code>{skill.name}</code>
                        </Heading>
                        <Text>{skill.description}</Text>
                        <TextLink href={skill.url} className="text-sm break-all">
                            {skill.url}
                        </TextLink>
                    </div>
                ))}
            </section>

            <section className="flex flex-col gap-6">
                <Heading size="lg" level={2}>
                    Install the skills
                </Heading>

                <div className="flex flex-col gap-3">
                    <Heading level={3}>In the app's repo</Heading>
                    <Text>
                        Claude Code picks them up in that repo, in a terminal or on the web. From the repo's root
                        folder:
                    </Text>
                    <Command>{`curl -fsSL ${install_url} | sh`}</Command>
                    <Text>
                        Then commit <code>.claude/skills</code> so every session in the repo has them.
                    </Text>
                </div>

                <div className="flex flex-col gap-3">
                    <Heading level={3}>On one computer</Heading>
                    <Text>Every Claude Code project on that computer picks them up.</Text>
                    <Command>{`curl -fsSL ${install_url} | sh -s -- --user`}</Command>
                </div>

                <div className="flex flex-col gap-3">
                    <Heading level={3}>In a claude.ai account</Heading>
                    <Text>
                        Add each skill's <code>SKILL.md</code> as a skill in the account's settings on claude.ai, so it
                        follows the account rather than one repo or computer.
                    </Text>
                </div>
            </section>

            <section className="flex flex-col gap-2 text-sm">
                <Heading size="lg" level={2}>
                    Sources
                </Heading>
                <ul className="flex list-disc flex-col gap-1 ps-5">
                    <li>
                        <TextLink href="https://code.claude.com/docs/en/skills">Claude Code docs: Skills</TextLink>
                    </li>
                </ul>
            </section>
        </main>
    );
}
