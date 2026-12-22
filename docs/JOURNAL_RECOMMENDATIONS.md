# Journal recommendation evidence

Recommendations compare the selected manuscript with journal scopes and recent
article abstracts. The displayed rank is manuscript fit; it is not an external
journal quartile or a Journal Impact Factor ranking.

All journal article text uses one shared TF-IDF vocabulary, so scores can be
compared across venues. Each result names its evidence basis and links its
nearest articles. With no article corpus, the result explicitly says **Journal
scope only**. A venue without matching evidence receives no numbered rank.
Semantic scores are enabled together after eligible corpora have matching
embeddings. While background indexing owns the local vector store, recommendations
use available article text without waiting for the indexing lock.

The previous OpenAlex client used unauthenticated cursor pagination. Current
[OpenAlex paging documentation](https://help.openalex.org/api/paging/) requires
a key beyond the first cursor page. The client now uses supported basic paging,
up to 100 results per request and the 10,000-record basic paging boundary. It
retains earlier successful pages if a later request fails. With no abstracts or low coverage, refresh also requests works with only titles.
It tries distinct electronic and print ISSNs, then Crossref when OpenAlex
fails or returns no articles. When the newest OpenAlex result predates the
last check, refresh also looks for newer Crossref deposits. An empty fetch
leaves the journal's last successful check unchanged. Failed fetch or embedding steps are reported in the
refresh status rather than being presented as a successful empty refresh.

The host configuration selects at most 100 recent abstracts per active journal
per refresh and schedules a refresh every seven days. Refreshes add new articles
and embed only missing vectors. Inspect `/api/corpus/refresh/status`; start a pass
with `POST /api/corpus/refresh/run`. Journal articles are separate from the user's
PDF library, and journal vector indexing uses its existing SPECTER2 model.

Historical journal entries remain available to submission history. SPE Drilling
& Completion and SPE Reservoir Evaluation & Engineering are inactive submission
targets following their [consolidation into SPE Journal](https://jpt.spe.org/spe-to-consolidate-all-peer-reviewed-papers-into-spe-journal).
Journal of Petroleum Science and Engineering is retained as a historical title;
its [successor is Geoenergy Science and Engineering](https://shop.elsevier.com/journals/geoenergy-science-and-engineering/2949-8910).
npj Clean Water uses the publisher's [online ISSN 2059-7037](https://www.nature.com/npjcleanwater/volumes).

The starter catalog includes the [online ISSN for SPE Journal](https://portal.issn.org/resource/ISSN/1930-0220)
and [both ISSNs for Geoenergy Science and Engineering](https://portal.issn.org/resource/ISSN-L/2949-8910).
Existing registry entries keep their identifiers. Use Edit to correct them.

## Official Journal Impact Factors

OpenAlex and Crossref supply articles only. The registry labels existing
catalog and manually entered IFs as unverified. Only a successful JCR lookup
or a confirmed JCR export import adds a report year. The saved IF continues
to drive the existing recommendation policy. Editing the IF or ISSN clears
the report year. No refresh rewrites the starter catalog.

- **Automatic lookup** requires [Web of Science Journals API](https://developer.clarivate.com/apis/wos-journal)
  access. Set `JFR_CLARIVATE_API_KEY` in the server environment, or
  `LABUI_DESKTOP_CLARIVATE_API_KEY` in the independent desktop app's launch
  environment. Restart the configured app. Refresh one active journal or all
  of them. Scheduled server runs use the same lookup. The Python command
  `jfr corpus update-if [journal_id]` checks just the IF.
- **Offline import** works in both registries. Choose **Import JCR CSV** and
  select an official, comma-separated Journal Citation Reports export with
  ISSN or eISSN and one annual column such as `2025 JIF`. Check the preview
  before confirming. The browser reads the file locally and sends matched
  values and the year to the existing journal editor. Use a trusted export,
  since the app cannot authenticate the file's origin. Unmatched, ambiguous,
  inactive and older entries are skipped. Each matched journal saves
  independently. The result lists failed saves for retry.

The API checks the two most recent completed calendar years, newest first.
A missing, nonnumeric or ambiguous response leaves the stored value intact.
A failed IF lookup and a failed article fetch are reported separately.
