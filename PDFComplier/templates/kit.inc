\makeatletter
\newwrite\floria@kmeta
\immediate\openout\floria@kmeta=\jobname.kmeta
\def\FloriaKit#1#2{\special{pdf:literal /FKIT << /K (#1) >> BDC}{#2}\special{pdf:literal EMC}}
\def\ps@fkitplain{%
  \let\@mkboth\@gobbletwo
  \let\@oddhead\@empty\let\@evenhead\@empty
  \def\@oddfoot{\reset@font\hfil\FloriaKit{PFOOT}{\thepage}\hfil}%
  \let\@evenfoot\@oddfoot
}
\def\ps@fkithead{%
  \let\@oddfoot\@empty\let\@evenfoot\@empty
  \def\@evenhead{\reset@font\FloriaKit{EPG}{\thepage}\hfil{\slshape\FloriaKit{EMK}{\leftmark}}}%
  \def\@oddhead{\reset@font{\slshape\FloriaKit{OMK}{\rightmark}}\hfil\FloriaKit{OPG}{\thepage}}%
}
\AddToHook{begindocument/end}{%
  \immediate\write\floria@kmeta{TWOSIDE \if@twoside 1\else 0\fi}%
  \immediate\write\floria@kmeta{ODDSIDE \the\oddsidemargin}%
  \immediate\write\floria@kmeta{EVENSIDE \the\evensidemargin}%
}
\AtEndDocument{\immediate\closeout\floria@kmeta}
\makeatother
\begin{document}
\thispagestyle{fkitplain}
\setcounter{page}{8}
\noindent\normalfont\FloriaKit{DIGS}{0123456789}\par
\noindent\normalfont\FloriaKit{BDIGS}{\bfseries 0123456789}\par
\noindent\normalfont\FloriaKit{SDIGS}{\scriptsize 0123456789}\par
\newpage
\pagestyle{fkithead}
\markboth{LEFTMARK}{RIGHTMARK}
\setcounter{page}{6}
Even page
\newpage
\setcounter{page}{7}
Odd page
\end{document}
