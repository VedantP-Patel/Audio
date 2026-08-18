#!/usr/bin/env python3
"""
Multi-Engine MCP Web Search & Fetch Server for Claude Code
Combines Live Web Search (HTML), StackOverflow, GitHub, and Full Page Fetching.
Handles long-tail queries, technical questions, and code searches reliably.
"""

import sys
import json
import os
import urllib.request
import urllib.parse
import urllib.error
import gzip
import re

def log(msg):
    sys.stderr.write(f"[mcp-search] {msg}\n")
    sys.stderr.flush()

def fetch_url(url, timeout=12):
    req = urllib.request.Request(
        url,
        headers={
            "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36",
            "Accept": "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            "Accept-Encoding": "gzip, deflate"
        }
    )
    with urllib.request.urlopen(req, timeout=timeout) as res:
        content = res.read()
        if res.info().get("Content-Encoding") == "gzip":
            content = gzip.decompress(content)
        return content.decode("utf-8", errors="ignore")

def extract_keywords(query, max_words=4):
    stopwords = {
        'this', 'that', 'with', 'from', 'works', 'how', 'what', 'when', 'where', 'which',
        'does', 'help', 'need', 'find', 'best', 'good', 'some', 'than', 'more', 'about'
    }
    words = [w for w in re.findall(r'[a-zA-Z0-9_\-\.]+', query) if len(w) > 2 and w.lower() not in stopwords]
    return ' '.join(words[:max_words])

def search_web_live(query, max_results=6):
    try:
        url = 'https://html.duckduckgo.com/html/'
        data = urllib.parse.urlencode({'q': query}).encode('utf-8')
        req = urllib.request.Request(
            url,
            data=data,
            headers={
                'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36',
                'Accept': 'text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8',
                'Content-Type': 'application/x-www-form-urlencoded'
            }
        )
        with urllib.request.urlopen(req, timeout=10) as res:
            html = res.read().decode('utf-8', errors='ignore')
            
            links = re.findall(r'<a class="result__snippet"[^>]*href="([^"]+)"[^>]*>([\s\S]*?)</a>', html)
            titles = re.findall(r'<h2 class="result__title">[\s\S]*?<a[^>]*href="([^"]+)"[^>]*>([\s\S]*?)</a>', html)
            
            results = []
            for i in range(min(len(titles), max_results)):
                href = titles[i][0]
                if 'uddg=' in href:
                    href = urllib.parse.unquote(href.split('uddg=')[1].split('&')[0])
                title = re.sub(r'<[^>]+>', '', titles[i][1]).strip()
                snippet = re.sub(r'<[^>]+>', '', links[i][1]).strip() if i < len(links) else ''
                results.append({
                    'title': title,
                    'url': href,
                    'snippet': snippet,
                    'source': 'Web'
                })
            return results
    except Exception as e:
        log(f"Live web search error: {e}")
        return []

def search_stackoverflow(query, max_results=3):
    try:
        kw = extract_keywords(query, max_words=3)
        if not kw:
            kw = query
        url = f"https://api.stackexchange.com/2.3/search/advanced?order=desc&sort=relevance&q={urllib.parse.quote(kw)}&site=stackoverflow"
        content = fetch_url(url, timeout=6)
        data = json.loads(content)
        results = []
        for item in data.get("items", [])[:max_results]:
            title = item.get("title", "")
            title = re.sub(r'&quot;', '"', title)
            title = re.sub(r'&amp;', '&', title)
            title = re.sub(r'&lt;', '<', title)
            title = re.sub(r'&gt;', '>', title)
            title = re.sub(r'&#39;', "'", title)
            results.append({
                "title": f"[StackOverflow] {title}",
                "url": item.get("link", ""),
                "snippet": f"Score: {item.get('score', 0)} | Answered: {item.get('is_answered', False)} | Tags: {', '.join(item.get('tags', []))}",
                "source": "StackOverflow"
            })
        return results
    except Exception as e:
        log(f"StackOverflow search error: {e}")
        return []

def search_github(query, max_results=3):
    try:
        kw = extract_keywords(query, max_words=3)
        if not kw:
            kw = query
        url = f"https://api.github.com/search/repositories?q={urllib.parse.quote(kw)}&per_page={max_results}&sort=stars"
        req = urllib.request.Request(url, headers={"User-Agent": "ClaudeCode-Assistant/1.0"})
        with urllib.request.urlopen(req, timeout=6) as res:
            data = json.loads(res.read())
            results = []
            for item in data.get("items", [])[:max_results]:
                desc = item.get("description") or "No description"
                results.append({
                    "title": f"[GitHub] {item.get('full_name')}",
                    "url": item.get("html_url"),
                    "snippet": f"Stars: {item.get('stargazers_count', 0)} | Language: {item.get('language', 'N/A')} | {desc}",
                    "source": "GitHub"
                })
            return results
    except Exception as e:
        log(f"GitHub search error: {e}")
        return []

def perform_search(query, max_results=6):
    all_results = []
    
    # 1. Primary Live Web Search
    web_res = search_web_live(query, max_results=max_results)
    all_results.extend(web_res)

    # 2. If web returned few or query is programming related, add GitHub & StackOverflow
    if len(all_results) < max_results:
        gh_res = search_github(query, max_results=3)
        so_res = search_stackoverflow(query, max_results=3)
        all_results.extend(gh_res)
        all_results.extend(so_res)

    # Deduplicate by URL
    seen = set()
    deduped = []
    for r in all_results:
        if r['url'] not in seen:
            seen.add(r['url'])
            deduped.append(r)

    if not deduped:
        return f"No results found for '{query}'. Try simplifying your search query or use fetch_web_page with a specific URL."

    output = []
    for i, r in enumerate(deduped[:max_results], 1):
        output.append(f"{i}. **{r['title']}**\n   URL: {r['url']}\n   Source: {r.get('source', 'Web')}\n   Snippet: {r['snippet']}")
    return "\n\n".join(output)

def handle_fetch_web_page(url):
    try:
        html = fetch_url(url, timeout=15)
        # Strip scripts, styles, navs
        html = re.sub(r'<script[\s\S]*?</script>', '', html, flags=re.IGNORECASE)
        html = re.sub(r'<style[\s\S]*?</style>', '', html, flags=re.IGNORECASE)
        html = re.sub(r'<header[\s\S]*?</header>', '', html, flags=re.IGNORECASE)
        html = re.sub(r'<footer[\s\S]*?</footer>', '', html, flags=re.IGNORECASE)
        html = re.sub(r'<nav[\s\S]*?</nav>', '', html, flags=re.IGNORECASE)
        # Text conversion
        text = re.sub(r'<[^>]+>', ' ', html)
        text = re.sub(r'\s+', ' ', text).strip()
        return text[:25000] # Return up to 25,000 chars of clean text
    except Exception as e:
        return f"Error fetching web page: {str(e)}"

def main():
    log("MCP Web Search Server is active...")
    while True:
        line = sys.stdin.readline()
        if not line:
            break
        
        line = line.strip()
        if not line:
            continue
        
        try:
            req = json.loads(line)
            req_id = req.get("id")
            method = req.get("method")
            params = req.get("params", {})

            if method == "initialize":
                response = {
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {
                        "protocolVersion": "2024-11-05",
                        "capabilities": {
                            "tools": {}
                        },
                        "serverInfo": {
                            "name": "web-search-pro",
                            "version": "2.1.0"
                        }
                    }
                }
            elif method == "notifications/initialized":
                continue
            elif method == "ping":
                response = {
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {}
                }
            elif method == "tools/list":
                response = {
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {
                        "tools": [
                            {
                                "name": "web_search",
                                "description": "Search the live web, technical documentation, articles, GitHub repositories, and StackOverflow for solutions, libraries, and answers.",
                                "inputSchema": {
                                    "type": "object",
                                    "properties": {
                                        "query": {
                                            "type": "string",
                                            "description": "The search query"
                                        },
                                        "max_results": {
                                            "type": "integer",
                                            "description": "Maximum results to return (default 6)",
                                            "default": 6
                                        }
                                    },
                                    "required": ["query"]
                                }
                            },
                            {
                                "name": "fetch_web_page",
                                "description": "Fetch and extract text content, documentation, or code examples from a specific URL.",
                                "inputSchema": {
                                    "type": "object",
                                    "properties": {
                                        "url": {
                                            "type": "string",
                                            "description": "The URL to fetch content from"
                                        }
                                    },
                                    "required": ["url"]
                                }
                            }
                        ]
                    }
                }
            elif method == "tools/call":
                tool_name = params.get("name")
                tool_args = params.get("arguments", {})
                
                if tool_name == "web_search":
                    query = tool_args.get("query", "")
                    max_results = tool_args.get("max_results", 6)
                    result_text = perform_search(query, max_results)
                    response = {
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": {
                            "content": [
                                {
                                    "type": "text",
                                    "text": result_text
                                }
                            ]
                        }
                    }
                elif tool_name == "fetch_web_page":
                    url = tool_args.get("url", "")
                    result_text = handle_fetch_web_page(url)
                    response = {
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": {
                            "content": [
                                {
                                    "type": "text",
                                    "text": result_text
                                }
                            ]
                        }
                    }
                else:
                    response = {
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "error": {
                            "code": -32601,
                            "message": f"Unknown tool: {tool_name}"
                        }
                    }
            else:
                response = {
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": {
                        "code": -32601,
                        "message": f"Method not found: {method}"
                    }
                }

            sys.stdout.write(json.dumps(response) + "\n")
            sys.stdout.flush()

        except Exception as e:
            log(f"Error handling request: {e}")
            if req_id is not None:
                err_resp = {
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": {
                        "code": -32603,
                        "message": str(e)
                    }
                }
                sys.stdout.write(json.dumps(err_resp) + "\n")
                sys.stdout.flush()

if __name__ == "__main__":
    main()
