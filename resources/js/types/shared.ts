export type SharedProps = {
    name: string;
    status: string | null;
    auth: { user: { name: string; email: string } | null };
    site_names: string[];
    sidebar_sites: { name: string; domain: string }[];
};
