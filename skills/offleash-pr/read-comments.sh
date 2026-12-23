#!/usr/bin/env bash
# Writes down the comments that are on a GitHub pull request, one discussion on a line, for the
# `set_pull_request_comments` tool of Offleash. It only reads from GitHub.
# Usage: read-comments.sh <owner> <repository> <number> <file to write>
set -euo pipefail
owner="$1" repository="$2" number="$3" file="$4"

# Bots hide text for themselves in HTML comments. An author that is null has left GitHub.
functions='
  def clean: gsub("(?s)<!--.*?-->"; "") | gsub("^\\s+|\\s+$"; "");
  def message: {
    author: (.author.login // "ghost"), text: (.body | clean), link: .url, written_at: (.createdAt | fromdateiso8601)
  };
  def messages: map(message | select(.text != ""));
'

read_pages() {
  gh api graphql --paginate -f owner="$owner" -f repository="$repository" -F number="$number" \
    -f query="$1" --jq "$functions $2 | select(.messages != [])"
}

read_threads() {
  read_pages '
    query($owner: String!, $repository: String!, $number: Int!, $endCursor: String) {
      repository(owner: $owner, name: $repository) { pullRequest(number: $number) {
        reviewThreads(first: 50, after: $endCursor) {
          pageInfo { hasNextPage endCursor }
          nodes {
            isResolved path line startLine diffSide
            comments(first: 100) { nodes { author { login } body url createdAt diffHunk } }
          }
        }
      } }
    }' '
    .data.repository.pullRequest.reviewThreads.nodes[] | {
      file: .path,
      side: (if .diffSide == "LEFT" then "old" else "new" end),
      line: .line,
      first_line: .startLine,
      code: (.comments.nodes[0].diffHunk | split("\n") | last | .[1:]),
      is_resolved: .isResolved,
      messages: (.comments.nodes | messages)
    }'
}

# `comments` are on the pull request as a whole, and `reviews` have the text above a review.
read_whole() {
  read_pages "
    query(\$owner: String!, \$repository: String!, \$number: Int!, \$endCursor: String) {
      repository(owner: \$owner, name: \$repository) { pullRequest(number: \$number) {
        $1(first: 100, after: \$endCursor) {
          pageInfo { hasNextPage endCursor }
          nodes { author { login } body url createdAt }
        }
      } }
    }" "
    .data.repository.pullRequest.$1.nodes[] | { is_resolved: false, messages: ([.] | messages) }"
}

{
  read_threads
  read_whole comments
  read_whole reviews
} > "$file"
