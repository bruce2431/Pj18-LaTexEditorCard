
\makeatletter
\providecommand{\texorpdfstring}[2]{#1}
\newcommand{\FloriaTocPg}[2]{%
  \texorpdfstring{\special{pdf:literal /FTOC << /I #1 >> BDC}#2\special{pdf:literal EMC}}{#2}%
}
\AddToHook{begindocument/end}{%
  \ifcsname pageref\endcsname
    \NewCommandCopy{\floria@orig@pageref}{\pageref}%
    \RenewDocumentCommand{\pageref}{sm}{%
      \texorpdfstring{%
        \special{pdf:literal /FPR << /L (#2) >> BDC}%
        \IfBooleanTF{#1}{\floria@orig@pageref*{#2}}{\floria@orig@pageref{#2}}%
        \special{pdf:literal EMC}%
      }{\IfBooleanTF{#1}{\floria@orig@pageref*{#2}}{\floria@orig@pageref{#2}}}%
    }%
  \fi
}
\newwrite\floria@meta
\immediate\openout\floria@meta=\jobname.fmeta
\gdef\floria@ps{headings}
\gdef\floria@atlas@list{}
\newcount\floria@mid
\floria@mid=0
\newcount\floria@bpages
\floria@bpages=0
\def\floria@regmark#1#2#3{%
  \ifx#2\@empty
    \def#3{-1}%
  \else
    \edef\floria@key{floria@mk@#1@\expandafter\detokenize\expandafter{#2}}%
    \@ifundefined{\floria@key}{%
      \global\advance\floria@mid by 1
      \expandafter\xdef\csname\floria@key\endcsname{\the\floria@mid}%
      \xdef\floria@atlas@list{\unexpanded\expandafter{\floria@atlas@list}\noexpand\floria@emitmark{\the\floria@mid}{#1}{\unexpanded\expandafter{#2}}}%
    }{}%
    \edef#3{\csname\floria@key\endcsname}%
  \fi
}
\def\floria@emitmark#1#2#3{%
  \noindent\special{pdf:literal /FATLAS << /Id #1 /Side (#2) >> BDC}{\slshape #3}\special{pdf:literal EMC}\par
}
\let\floria@orig@ps@headings\ps@headings
\def\ps@headings{%
  \floria@orig@ps@headings
  \let\@oddfoot\@empty\let\@evenfoot\@empty
  \def\@evenhead{\gdef\floria@ps{headings}\hfil}%
  \def\@oddhead{\gdef\floria@ps{headings}\hfil}%
}
\let\floria@orig@ps@plain\ps@plain
\def\ps@plain{%
  \floria@orig@ps@plain
  \let\@oddhead\@empty\let\@evenhead\@empty
  \def\@oddfoot{\gdef\floria@ps{plain}\hfil}%
  \let\@evenfoot\@oddfoot
}
\let\floria@orig@ps@empty\ps@empty
\def\ps@empty{%
  \floria@orig@ps@empty
  \def\@oddhead{\gdef\floria@ps{empty}\hfil}\let\@evenhead\@oddhead
  \let\@oddfoot\@empty\let\@evenfoot\@empty
}
\AddToHook{begindocument/before}{%
  \ifx\@oddhead\@empty
    \ifx\@oddfoot\@empty\pagestyle{empty}\else\pagestyle{plain}\fi
  \else
    \pagestyle{headings}%
  \fi
}
\AddToHook{shipout/before}{%
  \ifx\floria@in@atlas\@undefined
    \global\advance\floria@bpages by 1
    \protected@edef\floria@lm{\leftmark}%
    \protected@edef\floria@rm{\rightmark}%
    \floria@regmark{L}{\floria@lm}{\floria@lid}%
    \floria@regmark{R}{\floria@rm}{\floria@rid}%
    \immediate\write\floria@meta{P \the\floria@bpages\space \floria@ps\space \floria@lid\space \floria@rid}%
  \fi
}
\AtEndDocument{%
  \clearpage
  \gdef\floria@in@atlas{1}%
  \immediate\write\floria@meta{BODY_PAGES \the\floria@bpages}%
  \ifx\floria@atlas@list\@empty
    \immediate\write\floria@meta{HAS_ATLAS 0}%
  \else
    \immediate\write\floria@meta{HAS_ATLAS 1}%
    \pagestyle{empty}%
    \normalfont
    \floria@atlas@list
    \clearpage
  \fi
  \immediate\closeout\floria@meta
}
\makeatother
