
\makeatletter
\newwrite\floria@tmeta
\immediate\openout\floria@tmeta=\jobname.tmeta
\newbox\floria@tbox
\newenvironment{FloriaTikzBox}[1]{%
  \def\floria@tkey{#1}%
  \setbox\floria@tbox=\hbox\bgroup\ignorespaces
}{%
  \unskip\egroup
  \immediate\write\floria@tmeta{T \floria@tkey\space \the\wd\floria@tbox\space \the\ht\floria@tbox\space \the\dp\floria@tbox}%
  \pdfpagewidth=\wd\floria@tbox
  \pdfpageheight=\dimexpr\ht\floria@tbox+\dp\floria@tbox\relax
  \ifdim\pdfpagewidth<1pt \pdfpagewidth=1pt\fi
  \ifdim\pdfpageheight<1pt \pdfpageheight=1pt\fi
  \shipout\vbox to\pdfpageheight{\kern0pt\box\floria@tbox\vss}%
}
\AtEndDocument{\immediate\closeout\floria@tmeta}
\makeatother
\begin{document}
\hoffset=-1in
\voffset=-1in
