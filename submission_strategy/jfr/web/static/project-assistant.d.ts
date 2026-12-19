export interface Project {
  key: string;
  title?: string;
  parts?: string[];
  expanded?: string[];
  revision?: string;
  starter?: string;
  section?: string;
  manuscript?: string | null;
}
export function openProject(options: {
  token?: string;
  current?: Project | null;
  locked: boolean;
  question?: string;
  model?: string;
  answer?: string;
}): Promise<Project | null>;
