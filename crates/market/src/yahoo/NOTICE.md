# Third-party notice

The Yahoo Finance venue (`auth.rs`, `wire.rs`, `klines.rs`, `search.rs`, `quotes.rs`) adapts what
it needs of the request flow and wire formats of
[yfinance-rs](https://github.com/gramistella/yfinance-rs) 0.9 (cookie and crumb handling, the
chart, search and quote response shapes, the rules that tell a valid crumb from an error page).
It is rewritten for this crate's ports; no code is linked from the crate.

yfinance-rs is licensed under the MIT License:

    MIT License

    Copyright (c) 2025 Giovanni Ramistella

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE.
