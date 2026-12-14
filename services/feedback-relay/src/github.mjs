import { API_ORIGIN, REPOSITORY, HttpError, checkedIssueNumber, checkGithubUrl, encoder } from "./security.mjs";

const RECOVERY_PAGES = 5;
const REPLY_MARKER_RE = /<!-- r-battery-reply:[a-f0-9]{64} -->/;

function unescapePublicText(value) {
  return value
    .replace(/\\([\\`*_{}\[\]()#+.!|~-])/g, "$1")
    .replace(/&gt;/g, ">")
    .replace(/&lt;/g, "<")
    .replace(/&amp;/g, "&")
    .replace(/@\u200b/g, "@");
}

function extractUserReplyBody(raw) {
  // 剥离中继附加的隐藏标记、折叠诊断块、截图/采集 Markdown 段与固定标题，还原清爽正文，
  // 若附带了截图或采集记录则在末尾补一行简洁提示。
  let text = String(raw ?? "")
    .replace(/\r\n?/g, "\n")
    .replace(/\n*<!-- r-battery-reply:[a-f0-9]{64} -->\s*$/g, "");
  let hasCapture = false;
  text = text.replace(/\n*### 补充采集记录\n+[\s\S]*$/g, () => {
    hasCapture = true;
    return "";
  });
  let imageCount = 0;
  text = text.replace(/\n*### 补充截图\n+[\s\S]*$/g, match => {
    imageCount = (match.match(/!\[补充截图 \d+\]\(/g) ?? []).length;
    return "";
  });
  text = text
    .replace(/\n*### 补充诊断信息\n+<details>\n<summary>展开查看补充诊断信息<\/summary>[\s\S]*?<\/details>\s*$/g, "")
    .replace(/^\*\*反馈者补充\*\*(?:（应用版本：[^\n）]+）)?\n+/, "");
  const clean = unescapePublicText(text).trim();
  const badges = [];
  if (imageCount > 0) badges.push(`${imageCount} 张截图`);
  if (hasCapture) badges.push("采集记录 raw.jsonl");
  if (!badges.length) return clean;
  const note = `[已附带 ${badges.join(" · ")}]`;
  return clean ? `${clean}\n${note}` : note;
}

export class GithubRejected extends Error {
  constructor(status) { super("GitHub rejected the request."); this.status = status; }
}

export class GithubRateLimited extends HttpError {
  constructor(retryAfter) {
    super(429, "github_rate_limited", "GitHub is rate limiting feedback. Try again later.", true, retryAfter);
  }
}

export class Github {
  constructor(token, author, fetchImpl = fetch, now = Date.now) {
    this.token = token;
    this.author = author.toLowerCase();
    this.fetch = fetchImpl.bind(globalThis);
    this.now = now;
  }

  authored(value) { return value?.user?.login?.toLowerCase() === this.author; }

  async request(path, body) {
    // path is built exclusively by this class; credentials never follow redirects.
    const response = await this.fetch(`${API_ORIGIN}/repos/${REPOSITORY}${path}`, {
      method: body === undefined ? "GET" : "POST",
      redirect: "manual",
      headers: {
        "Authorization": `Bearer ${this.token}`,
        "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
        "User-Agent": "X-Battery-Feedback",
        ...(body === undefined ? {} : { "Content-Type": "application/json" }),
      },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(8_000),
    });
    if (!response.ok) {
      if ([403, 429].includes(response.status)) {
        const retryAfter = Number(response.headers.get("Retry-After"));
        const reset = Number(response.headers.get("X-RateLimit-Reset"));
        const exhausted = response.headers.get("X-RateLimit-Remaining") === "0";
        const delay = Number.isSafeInteger(retryAfter) && retryAfter > 0 ? retryAfter : 0;
        let limited = response.status === 429 || exhausted || delay > 0;
        if (!limited) {
          const details = await response.json().catch(() => null);
          limited = typeof details?.message === "string" && /rate limit|abuse detection/i.test(details.message);
        }
        if (limited) {
          const untilReset = exhausted && Number.isSafeInteger(reset) && reset > 0
            ? Math.max(0, reset - Math.floor(this.now() / 1000)) : 0;
          throw new GithubRateLimited(Math.max(delay, untilReset) || 60);
        }
      }
      // Only an explicit rejection is safe to distinguish from a lost POST
      // response. 5xx/timeouts remain uncertain and are reconciled, never resent.
      if ([400, 401, 403, 404, 410, 422].includes(response.status)) throw new GithubRejected(response.status);
      throw new HttpError(502, "github_unavailable", "GitHub is temporarily unavailable.", true);
    }
    const value = await response.json();
    if (body !== undefined && response.status !== 201) throw new Error("Unexpected GitHub write response.");
    return value;
  }

  issueReceipt(value) {
    const number = checkedIssueNumber(value?.number);
    if (value.pull_request) throw new Error("Expected an issue.");
    return { number, url: checkGithubUrl(value.html_url, number), replyAccess: true };
  }

  commentReceipt(value, number) {
    const id = checkedIssueNumber(value?.id);
    if (typeof value.created_at !== "string" || !Number.isFinite(Date.parse(value.created_at))) throw new Error("Invalid comment timestamp.");
    return { id, url: checkGithubUrl(value.html_url, number, id), createdAt: value.created_at };
  }

  async createIssue(title, body) {
    const value = await this.request("/issues", { title, body });
    if (!this.authored(value)) throw new Error("Unexpected issue author.");
    return this.issueReceipt(value);
  }
  async createReply(number, body) {
    const value = await this.request(`/issues/${number}/comments`, { body });
    if (!this.authored(value)) throw new Error("Unexpected comment author.");
    return this.commentReceipt(value, number);
  }

  async findIssue(marker, since, startPage, checkpoint = async () => {}) {
    // Do not depend on GitHub Search indexing to recover an interrupted write.
    const threshold = since - 60_000;
    let page = Number.isSafeInteger(startPage) && startPage > 0 ? startPage : 1;
    for (let scanned = 0; scanned < RECOVERY_PAGES; scanned++) {
      const rows = await this.request(`/issues?state=all&sort=created&direction=desc&per_page=100&page=${page}`);
      if (!Array.isArray(rows)) throw new Error("Invalid issue list.");
      for (const row of rows) {
        if (!row.pull_request && this.authored(row) && typeof row.body === "string"
          && row.body.includes(marker)) return this.issueReceipt(row);
      }
      const finished = rows.length < 100 || rows.some(row => Date.parse(row.created_at) < threshold);
      await checkpoint(finished ? null : page + 1);
      if (finished) return null;
      page++;
    }
    return null;
  }

  async issue(number) {
    const value = await this.request(`/issues/${number}`);
    if (value.number !== number || value.pull_request) throw new Error("Unexpected issue.");
    return value;
  }

  async recentComments(number, count, maxPages = 3) {
    if (!Number.isSafeInteger(count) || count < 0) throw new Error("Invalid comment count.");
    const last = Math.max(1, Math.ceil(count / 100));
    const first = Math.max(1, last - maxPages + 1);
    const comments = [];
    for (let page = first; page <= last; page++) {
      const rows = await this.request(`/issues/${number}/comments?per_page=100&page=${page}`);
      if (!Array.isArray(rows)) throw new Error("Invalid comment list.");
      comments.push(...rows);
    }
    return { comments, truncated: first > 1 };
  }

  async findReply(number, marker, startPage, checkpoint = async () => {}) {
    let page = startPage;
    if (!Number.isSafeInteger(page) || page < 1) {
      const issue = await this.issue(number);
      const count = issue.comments ?? 0;
      if (!Number.isSafeInteger(count) || count < 0) throw new Error("Invalid comment count.");
      page = Math.max(1, Math.ceil(count / 100));
      await checkpoint(page);
    }
    for (let scanned = 0; scanned < RECOVERY_PAGES; scanned++) {
      const rows = await this.request(`/issues/${number}/comments?per_page=100&page=${page}`);
      if (!Array.isArray(rows)) throw new Error("Invalid comment list.");
      const found = rows.find(row => this.authored(row) && typeof row.body === "string" && row.body.includes(marker));
      if (found) return this.commentReceipt(found, number);
      await checkpoint(page === 1 ? null : page - 1);
      if (page === 1) return null;
      page--;
    }
    return null;
  }

  async thread(number) {
    const value = await this.issue(number);
    const { comments, truncated } = await this.recentComments(number, value.comments ?? 0);
    const result = {
      issue: {
        number,
        url: checkGithubUrl(value.html_url, number),
        title: String(value.title ?? ""),
        state: value.state === "closed" ? "closed" : "open",
        body: String(value.body ?? "").replace(/\n?<!-- r-battery-feedback:[a-f0-9]{64} -->/g, ""),
        createdAt: value.created_at,
        updatedAt: value.updated_at,
      },
      comments: comments.flatMap(row => {
        if (typeof row.body !== "string") return [];
        const isRelayReply = REPLY_MARKER_RE.test(row.body);
        if (isRelayReply) {
          // 仅接受中继账号发布且携带回复标记的补充评论，防止外部评论伪造用户气泡。
          if (!this.authored(row)) return [];
          return [{
            ...this.commentReceipt(row, number),
            body: extractUserReplyBody(row.body),
            author: String(row.user?.login ?? ""),
            isMaintainer: false,
          }];
        }
        if (!["OWNER", "MEMBER", "COLLABORATOR"].includes(row.author_association)) return [];
        return [{
          ...this.commentReceipt(row, number),
          body: row.body,
          author: String(row.user?.login ?? ""),
          isMaintainer: true,
        }];
      }),
      commentsTruncated: truncated,
    };
    while (result.comments.length && encoder.encode(JSON.stringify(result)).byteLength > 500 * 1024) {
      result.comments.shift();
      result.commentsTruncated = true;
    }
    if (encoder.encode(JSON.stringify(result)).byteLength > 500 * 1024) throw new Error("Oversized issue response.");
    return result;
  }
}
