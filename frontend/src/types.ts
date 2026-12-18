// API contract types — frozen from the Python app (docs/DESKTOP_APP_PLAN.md §3).
// The Rust engine serves these exact shapes; keep in sync with tests-parity.

// ── GET /api/library ──────────────────────────────────────────────────────────

export interface LibraryPaper {
  paper_id: string;
  title: string;
  /** JSON-list string (e.g. '["A","B"]') or plain string; may be null. */
  authors: string | null;
  year: number | null;
  doi: string | null;
  journal: string | null;
  abstract: string | null;
  folder_id: string | null;
  note_count: number;
  has_pdf: boolean;
}

export interface LibraryFolder {
  id: string;
  name: string;
  count: number;
}

export interface PaperDetail {
  paper_id: string;
  title: string | null;
  authors: string | null;
  year: number | null;
  doi: string | null;
  journal: string | null;
  abstract: string | null;
  pdf_available: boolean;
  citation_key: string | null;
  summary: string;
  summary_ready: boolean;
  sections: { name: string | null; page_start: number | null; page_end: number | null }[];
}

export interface PaperClip {
  clip_id: string;
  paper_id: string;
  page: number;
  type: "highlight" | "figure";
  text: string;
  note: string;
  image_path: string;
  rect: string;
  manuscript_id: string;
  created_at: number;
}

export interface LibraryResponse {
  papers: LibraryPaper[];
  /** Count after q/folder filters (pagination applies to this). */
  total: number;
  /** Whole-library count, ignoring filters. */
  total_all: number;
  unfiled: number;
  folders: LibraryFolder[];
  page: number;
  page_size: number;
}

// ── POST /api/rag/search ──────────────────────────────────────────────────────

export interface SearchBody {
  query: string;
  top_k?: number;
  selected_paper_ids?: string[];
}

export interface SearchResult {
  chunk_id: string;
  paper_id: string;
  section_name: string | null;
  page_start: number | null;
  page_end: number | null;
  text: string;
  title: string | null;
  authors: string | null;
  year: number | null;
  doi: string | null;
  journal: string | null;
  url: string | null;
  abstract: string | null;
  citation_key?: string | null;
}

export interface SearchResponse {
  results: SearchResult[];
  total: number;
}

// ── POST /api/rag/query (SSE) ─────────────────────────────────────────────────

export interface QueryBody {
  project?: { key: string; parts: string[]; revision: string; section?: string };
  include_history?: boolean;
  style_revision?: string;
  doc_context?: string;
  query: string;
  agent?: string;
  session_id?: string;
  gen_model?: string;
  gen_provider?: string;
  gen_scope?: string;
  web_search?: boolean;
  top_k?: number;
  selected_paper_ids?: string[];
  library_only?: boolean;
}

/** One numbered source card per paper; `n` matches inline [n] citations. */
export interface SourceCard {
  n: number | null;
  paper_id: string;
  citation_key: string | null;
  title: string;
  authors: string | null;
  year: number | null;
  doi: string | null;
  journal: string | null;
  volume: string | null;
  issue: string | null;
  pages: string | null;
  publisher: string | null;
  url: string | null;
  section_name: string | null;
  page_start: number | null;
  page_end: number | null;
}

export interface WebResult {
  index: number;
  title: string;
  url: string;
  snippet: string;
}

export interface SessionEvent {
  session_id: string;
  is_new: boolean;
}

export interface PapersEvent {
  papers: SourceCard[];
  agent: string;
}

export interface DoneEvent {
  citations_ok: boolean;
  /** Final cleaned answer incl. appended "## References". */
  answer: string;
}

// ── GET /api/rag/models ───────────────────────────────────────────────────────

export interface ModelInfo {
  name: string;
  size_gb?: number | null;
  family?: string | null;
  parameter_size?: string | null;
  quantization?: string | null;
  is_default: boolean;
  configured_only?: boolean;
}

export interface ModelsResponse {
  default: string;
  models: ModelInfo[];
  error?: string;
  provider?: string;
  provider_label?: string;
  selection_scope?: string;
  cloud?: boolean;
  configured?: boolean;
  discovery_warning?: string | null;
}

// ── GET /api/rag/agents ───────────────────────────────────────────────────────

export interface AgentConfig {
  name: string;
  category: string;
  icon: string;
  description: string;
  placeholder: string;
  top_k: number;
  examples: string[];
}

export type AgentsResponse = Record<string, AgentConfig>;

// ── GET /api/rag/papers/sample ────────────────────────────────────────────────

export interface SamplePapersResponse {
  papers: { paper_id: string; title: string }[];
}

// ── GET /api/rag/sessions ─────────────────────────────────────────────────────

export interface SessionSummary {
  session_id: string;
  title: string;
  agent_id: string;
  /** Unix epoch seconds. */
  created_at: number;
  updated_at: number;
  turn_count: number;
}

export interface SessionTurn {
  turn_id: string;
  turn_index: number;
  role: "user" | "assistant" | string;
  content: string;
  agent_id: string | null;
  /** Legacy id-only list; full cards live in `sources`. */
  papers: string[];
  sources: SourceCard[];
  web: WebResult[];
  created_at: number;
}

export interface SessionDetail extends SessionSummary {
  project_key?: string | null;
  turns: SessionTurn[];
}
// ── Lab: equipment inventory (/api/equipment) ────────────────────────────────

export type EquipmentStatus =
  | "operational"
  | "in_use"
  | "maintenance"
  | "out_of_service"
  | "retired";

export interface EquipmentSummary {
  total: number;
  active: number;
  attention: number;
  due_soon: number;
}

export interface EquipmentItem {
  id: string;
  name: string;
  description: string;
  category: string;
  manufacturer: string;
  model: string;
  serial_number: string;
  asset_tag: string | null;
  location: string;
  owner: string;
  status: EquipmentStatus;
  purchased_on: string | null;
  commissioned_on: string | null;
  warranty_until: string | null;
  calibration_due_on: string | null;
  next_maintenance_on: string | null;
  vendor_name: string;
  vendor_contact: string;
  vendor_email: string;
  vendor_phone: string;
  vendor_url: string;
  notes: string;
  created_at: string;
  updated_at: string;
  due_on: string | null;
  overdue: boolean;
  photo_id: string | null;
  last_maintenance_on: string | null;
}

export type EquipmentInput = Partial<
  Omit<EquipmentItem, "id" | "created_at" | "updated_at" | "due_on" | "overdue" | "photo_id" | "last_maintenance_on">
>;

export interface EquipmentListResponse {
  today: string;
  items: EquipmentItem[];
  total: number;
  limit: number;
  offset: number;
  summary: EquipmentSummary;
}

export interface MaintenanceRecord {
  id: string;
  equipment_id: string;
  title: string;
  kind: "service" | "repair" | "calibration" | "inspection";
  status: "planned" | "in_progress" | "completed" | "cancelled";
  scheduled_for: string;
  completed_on: string | null;
  performed_by: string;
  next_due_on: string | null;
  notes: string;
  created_at: string;
  updated_at: string;
}

export interface InteractionRecord {
  id: string;
  equipment_id: string;
  subject: string;
  occurred_on: string;
  channel: "email" | "phone" | "meeting" | "visit" | "portal" | "other";
  contact: string;
  reference: string;
  follow_up_on: string | null;
  status: "open" | "closed";
  notes: string;
  created_at: string;
  updated_at: string;
}

export interface MilestoneRecord {
  id: string;
  equipment_id: string;
  title: string;
  occurs_on: string;
  notes: string;
  created_at: string;
  updated_at: string;
}

export interface EquipmentFile {
  id: string;
  equipment_id: string;
  kind: "photo" | "document";
  original_name: string;
  stored_name: string;
  mime_type: string;
  byte_size: number;
  caption: string;
  maintenance_id: string | null;
  interaction_id: string | null;
  created_at: string;
}

export interface EquipmentDetail extends EquipmentItem {
  maintenance: MaintenanceRecord[];
  interactions: InteractionRecord[];
  milestones: MilestoneRecord[];
  files: EquipmentFile[];
  dates: { title: string; date: string; notes?: string }[];
}

// ── Lab: journals, manuscripts, submissions ─────────────────────────────────

export interface Journal {
  id: string;
  name: string;
  publisher: string;
  publisher_family: string;
  issn_print: string | null;
  issn_electronic: string | null;
  is_fully_oa: number;
  is_hybrid_oa: number;
  impact_factor: number | null;
  society_affiliation: string | null;
  submission_url: string | null;
  abstract_format: string | null;
  scope_statement: string | null;
  last_corpus_refresh: string | null;
  metadata_json: string;
}

export interface JournalStats {
  total: number;
  with_abstract: number | null;
  oldest: string | null;
  newest: string | null;
  top_topics: [string, number][];
}

export interface Manuscript {
  // List projection only. Publication is derived from journal attempts.
  is_published?: 0 | 1;
  id: string;
  title: string;
  abstract: string;
  abstract_format: string | null;
  principal_claim: string;
  techniques_json: string;
  figures_json: string;
  authors_json?: string;
  corresponding_author?: string;
  target_journal?: string;
  file_links_json?: string;
  bibtex_key: string | null;
  created_at: string;
  updated_at: string;
}

export interface SubmissionSummary {
  id: string;
  manuscript_id: string;
  journal_id: string;
  current_state: string;
  submitted_at: string | null;
  manuscript_number: string;
  revision_suffix: string;
  created_at: string;
  updated_at: string;
  publication_date: string | null;
  publication_doi: string | null;
  publication_url: string | null;
  publication_pdf: string | null;
  publication_pdf_name: string | null;
  manuscript_title?: string;
  journal_name?: string;
}

export interface SubmissionTransition {
  id: number;
  submission_id: string;
  from_state: string | null;
  to_state: string;
  transitioned_at: string;
  notes: string | null;
  occurred_on: string | null;
  date_estimated?: boolean;
  rejection_reason?: string | null;
  label?: string;
  round?: number | null;
}

export interface ReviewerComment {
  id: number;
  submission_id: string;
  round: number;
  reviewer_number: number;
  comment_text: string;
  response_text: string | null;
  received_at: string;
  is_addressed: number;
}

export interface WorkflowStage {
  key: string;
  label: string;
  status: "current" | "complete" | "unrecorded" | "future";
  x: number;
  lines: string[];
  recorded: boolean;
  date: string | null;
  date_estimated?: boolean;
}

export interface ReviewRound {
  number: number;
  comments: ReviewerComment[];
  total: number;
  addressed: number;
}

export interface SubmissionWorkflow {
  label: string;
  hint: string;
  stages: WorkflowStage[];
  timeline: SubmissionTransition[];
  round: number;
  rounds: ReviewRound[];
  total: number;
  addressed: number;
  pending: number;
  response_percent: number;
  days_in_stage: number;
  can_resubmit: boolean;
  stage_date_known: boolean;
  started_on: string | null;
  started_on_estimated?: boolean;
  submitted_on?: string | null;
  submitted_on_estimated?: boolean;
  approximate_stage?: boolean;
  can_publish: boolean;
  closed: boolean;
}

export interface SubmissionCorrection {
  id: number;
  submission_id: string;
  transition_id: number;
  previous_to_state: string;
  corrected_to_state: string;
  audit_note: string;
  corrected_at: string;
}

export interface SubmissionDetail extends SubmissionSummary {
  reviewer_comments: ReviewerComment[];
  transitions: SubmissionTransition[];
  corrections: SubmissionCorrection[];
  workflow: SubmissionWorkflow;
}

export interface ReviewPaper {
  paper_id: string;
  title: string;
  authors: string;
  year: number | null;
  doi: string;
  journal: string;
  abstract_present: boolean;
  note_count: number;
  has_pdf: boolean;
}

export interface ReviewDuplicate {
  candidates: ReviewPaper[];
  match: "doi" | "title";
  score: number;
  shared_tokens: number;
  title_verified: boolean;
  doi_verified: boolean;
  year_conflict: boolean;
  recommendation: string;
}

export interface ReviewSuggestion {
  field: "doi" | "year" | "abstract";
  current: string | number | null;
  suggested: string | number;
  source_paper_id: string;
  source_title: string;
  reason: string;
  title_verified: boolean;
  doi_verified: boolean;
  truncated: boolean;
}

export interface ReviewEnrichment {
  paper_id: string;
  title: string;
  suggestions: ReviewSuggestion[];
}

export interface LibraryReviewPreview {
  duplicates: ReviewDuplicate[];
  enrichment: ReviewEnrichment[];
  folder_suggestions: {
    paper_id: string; title: string; folder_id: string; folder_name: string; matched_terms: string[];
  }[];
  title_repairs: {
    paper_id: string; current: string; suggested: string | null; source_paper_id: string | null; reason: string;
  }[];
  external_lookups: boolean;
  records_modified: boolean;
  note: string;
}
